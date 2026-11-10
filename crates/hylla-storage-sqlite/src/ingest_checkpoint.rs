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

use crate::apply::{prevalidate_apply_batch_at, write_candidate_batch};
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
        result_receipt
    FROM ingest_checkpoints
    WHERE artifact_id = ?1 AND branch = ?2
";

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

                let batch_version = structural_validation?;
                vector_validation?;
                validate_candidate_guards(&tx, &request)?;
                crate::placement::validate(&tx, &request)?;
                let apply_report = write_candidate_batch(
                    &tx,
                    &request.changes,
                    batch_version,
                    &request.retained_nodes,
                    &request.authoritative_outbound_sources,
                )?;
                record_retained_summary_replacements(&tx, &request)?;
                crate::placement::write(&tx, &request)?;
                let embedding_report = this.write_prevalidated_embedding_outcomes(
                    &tx,
                    &request.changes.scope,
                    &request.embeddings,
                )?;

                store_applied_checkpoint(&tx, &request, apply_report, embedding_report)?;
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

                tx.execute(
                    "INSERT INTO structural_publications (artifact_id, branch, snapshot, mapping_required) VALUES (?1, ?2, ?3, ?4)",
                    (request.artifact.artifact_id.as_str(), request.artifact.branch.as_str(), request.candidate.value(), checkpoint.publication_mapping.is_some()),
                )?;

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
            invert_applied_candidate(&tx, scoped)?;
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
    crate::placement::invert(tx, scoped)?;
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
               AND version_start = ?3",
        scoped,
    )?;
    tx.execute(
        "DELETE FROM edges
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND version_start = ?3",
        scoped,
    )?;
    tx.execute(
        "UPDATE nodes SET version_end = NULL
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND version_end = ?3",
        scoped,
    )?;
    tx.execute(
        "UPDATE edges SET version_end = NULL
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND version_end = ?3",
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

    // The candidate was never published; its retry is made at its own time.
    tx.execute(
        "DELETE FROM snapshots
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND snapshot = ?3",
        scoped,
    )?;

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

fn validate_candidate_generation(
    tx: &Connection,
    request: &IngestCandidateApply,
    guard: &hylla_storage::CandidateGenerationGuard,
) -> Result<(Option<String>, Option<String>), SqliteError> {
    use rusqlite::OptionalExtension;
    if request
        .expected_base
        .is_none_or(|base| guard.expected_version_start > base)
        || guard.expected_version_start >= request.candidate
        || guard.expected_uuid.is_empty()
    {
        return Err(corrupt(
            &request.artifact,
            "invalid candidate generation guard",
        ));
    }
    let row = tx
        .query_row(
            "SELECT own_content_fingerprint, file_path FROM nodes WHERE scope_kind='artifact' \
         AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND version_start=?4 \
         AND uuid=?5 AND version_end IS NULL",
            rusqlite::params![
                request.artifact.artifact_id.as_str(),
                request.artifact.branch.as_str(),
                guard.node_id.as_str(),
                guard.expected_version_start.value(),
                guard.expected_uuid
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.ok_or_else(|| corrupt(&request.artifact, "candidate generation guard drifted"))
}

pub(crate) fn candidate_file_contains(
    request: &IngestCandidateApply,
    path: &str,
    id: &hylla_model::NodeId,
    stored_path: Option<&str>,
) -> bool {
    let Some(evicted_path) = request
        .changes
        .evict_file_paths
        .iter()
        .find(|p| p.as_str() == path)
    else {
        return false;
    };
    let bounds = hylla_model::scope::evict_id_bounds(&request.artifact, evicted_path);
    let id = id.as_str();
    stored_path == Some(path)
        || id == bounds.exact_primary.as_str()
        || id == bounds.exact_content_anchor.as_str()
        || (id >= bounds.primary_children.start.as_str()
            && id < bounds.primary_children.end.as_str())
        || (id >= bounds.content_anchor_children.start.as_str()
            && id < bounds.content_anchor_children.end.as_str())
}

fn validate_candidate_guards(
    tx: &Connection,
    request: &IngestCandidateApply,
) -> Result<(), SqliteError> {
    use rusqlite::OptionalExtension;
    let mut retained = std::collections::HashSet::new();
    for keep in &request.retained_nodes {
        let guard = &keep.generation;
        if !retained.insert(&guard.node_id)
            || request
                .changes
                .nodes
                .iter()
                .any(|node| node.core.id == guard.node_id)
            || !request
                .changes
                .evict_file_paths
                .iter()
                .any(|path| path.as_str() == keep.file_path)
        {
            return Err(corrupt(
                &request.artifact,
                "duplicate, conflicting or foreign retained node",
            ));
        }
        let (key, path) = validate_candidate_generation(tx, request, guard)?;
        let key = key
            .map(|raw| {
                serde_json::from_value::<hylla_model::OwnContentFingerprint>(
                    serde_json::Value::String(raw),
                )
            })
            .transpose()?;
        if key.as_ref() != Some(&keep.expected_own_content)
            || !candidate_file_contains(request, &keep.file_path, &guard.node_id, path.as_deref())
        {
            return Err(corrupt(
                &request.artifact,
                "retained own-content key or file membership drifted",
            ));
        }
    }
    let mut sources = std::collections::HashSet::new();
    for guard in &request.authoritative_outbound_sources {
        if !sources.insert(&guard.node_id) {
            return Err(corrupt(
                &request.artifact,
                "duplicate authoritative outbound source",
            ));
        }
        validate_candidate_generation(tx, request, guard)?;
        if let Some(keep) = request
            .retained_nodes
            .iter()
            .find(|keep| keep.generation.node_id == guard.node_id)
            && keep.generation != *guard
        {
            return Err(corrupt(
                &request.artifact,
                "conflicting candidate generation guards",
            ));
        }
    }
    let artifact_prefix = request.artifact.to_string();
    let corpus_prefix = hylla_model::corpus_concept_namespace().to_string();
    let survives =
        |id: &hylla_model::NodeId| -> Result<bool, SqliteError> {
            let in_namespace = |prefix: &str| {
                id.as_str()
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            };
            if in_namespace(&corpus_prefix) {
                // Corpus metadata has its own clock; public concept reads use HEAD,
                // not the member artifact's snapshot.
                return tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind='corpus' \
                 AND artifact_id='' AND branch='' AND node_id=?1 AND version_end IS NULL)",
                        [id.as_str()],
                        |row| row.get(0),
                    )
                    .map_err(SqliteError::from);
            }
            if !in_namespace(&artifact_prefix) {
                return Ok(false);
            }
            if let Some(node) = request
                .changes
                .nodes
                .iter()
                .find(|node| &node.core.id == id)
            {
                return Ok(node.version.version_end.is_none());
            }
            if retained.contains(id) {
                return Ok(true);
            }
            let path: Option<Option<String>> = tx
                .query_row(
                    "SELECT file_path FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 \
             AND branch=?2 AND node_id=?3 AND version_end IS NULL",
                    rusqlite::params![
                        request.artifact.artifact_id.as_str(),
                        request.artifact.branch.as_str(),
                        id.as_str()
                    ],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(path.is_some_and(|path| {
                !request.changes.evict_file_paths.iter().any(|evict| {
                    candidate_file_contains(request, evict.as_str(), id, path.as_deref())
                })
            }))
        };
    for source in &sources {
        if !survives(source)? {
            return Err(corrupt(
                &request.artifact,
                "authoritative source is absent from candidate",
            ));
        }
    }
    for edge in &request.changes.edges {
        if sources.contains(&edge.from)
            && crate::apply::ingest_owns_edge(edge)
            && edge.version.version_end.is_some()
        {
            return Err(corrupt(
                &request.artifact,
                "authoritative outbound set contains a closed owned edge",
            ));
        }
        if !request.retained_nodes.is_empty() || !sources.is_empty() {
            let from_survives = survives(&edge.from)?;
            let to_survives = survives(&edge.to)?;
            if !from_survives || !to_survives {
                return Err(corrupt(
                    &request.artifact,
                    format!(
                        "candidate edge endpoint is absent: from={} (survives={from_survives}), to={} (survives={to_survives})",
                        edge.from, edge.to,
                    ),
                ));
            }
        }
    }
    Ok(())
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
            "SELECT kind, name, CASE WHEN content_source_version IS NULL THEN content ELSE \
             (SELECT source.content FROM nodes source WHERE source.scope_kind=nodes.scope_kind \
              AND source.artifact_id=nodes.artifact_id AND source.branch=nodes.branch \
              AND source.node_id=nodes.node_id AND source.version_start=nodes.content_source_version) END, \
             locator_json, uuid, enrichment_json FROM nodes \
             WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 \
             AND version_start=?4 AND version_end IS NULL",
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

pub(crate) fn checkpoint_in_transaction(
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
            result_receipt
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
            ?11, ?12, 'applied', ?13, ?14,
            ?15, ?16, ?17, ?18, ?19, ?20, NULL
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
            result_receipt = NULL",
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

    Ok(IngestCheckpoint {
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

    use hylla_model::{ConfidenceTier, Edge, EdgeFamily, Node, SnapshotWindow};
    use hylla_storage::{
        ArtifactMeta, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, IngestCandidateApply,
        IngestFinalize, Storage, StorageError,
    };
    use rusqlite::types::Value;

    use super::*;

    fn geometry_effect(node: &Node, at: Snapshot) -> hylla_storage::CandidatePlacementEffect {
        hylla_storage::CandidatePlacementEffect {
            target: hylla_storage::CandidatePlacementTarget::CandidateNew(node.core.id.clone()),
            expected: None,
            coordinates: hylla_storage::PlacementCoordinates {
                file_path: "src/lib.rs".into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
            },
            valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(at)).unwrap(),
        }
    }

    async fn geometry_content(storage: &SqliteStorage, node: &Node) -> hylla_model::GenerationId {
        let id = node.core.id.to_string();
        let raw: String = storage
            .conn
            .with_read(move |conn| {
                conn.query_row(
                    "SELECT uuid FROM nodes WHERE node_id=?1 AND version_end IS NULL",
                    [id.as_str()],
                    |row| row.get(0),
                )
                .map_err(SqliteError::from)
            })
            .await
            .unwrap();
        hylla_model::GenerationId::parse(raw).unwrap()
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct GeometryLifecycleRow {
        uuid: String,
        content_uuid: String,
        node_id: String,
        file_path: String,
        coordinates: [i64; 6],
        start: i64,
        end: i64,
    }

    async fn geometry_lifecycle_rows(storage: &SqliteStorage) -> Vec<GeometryLifecycleRow> {
        let artifact = artifact();
        storage
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(
                    "SELECT uuid, content_uuid, node_id, file_path, start_byte, end_byte, \
                 start_line, start_col, end_line, end_col, snapshot_start, snapshot_end \
                 FROM placement_geometry WHERE artifact_id=?1 AND branch=?2 \
                 ORDER BY node_id, content_uuid, snapshot_start, uuid",
                )?;
                let mut rows =
                    statement.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;
                let mut result = Vec::new();
                while let Some(row) = rows.next()? {
                    result.push(GeometryLifecycleRow {
                        uuid: row.get(0)?,
                        content_uuid: row.get(1)?,
                        node_id: row.get(2)?,
                        file_path: row.get(3)?,
                        coordinates: [
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            row.get(7)?,
                            row.get(8)?,
                            row.get(9)?,
                        ],
                        start: row.get(10)?,
                        end: row.get(11)?,
                    });
                }
                Ok::<_, SqliteError>(result)
            })
            .await
            .unwrap()
    }

    async fn geometry_lifecycle_fixture() -> (SqliteStorage, Node, Vec<GeometryLifecycleRow>) {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let mut node = eligible_node("geometry-lifecycle", c1);
        node.core.locator = hylla_test_support::fixtures::make_located_node(
            &artifact(),
            "geometry-lifecycle",
            c1.value(),
            "0123456789abcdef",
        )
        .core
        .locator;
        let mut request = candidate_request(
            None,
            c1,
            vec![node.clone()],
            vec![],
            digest('a'),
            digest('b'),
        );
        request.geometry_effects.push(geometry_effect(&node, c1));
        storage.apply_ingest_candidate(request).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let content = geometry_content(&storage, &node).await;
        let rows = geometry_lifecycle_rows(&storage).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content_uuid, content.as_str());
        assert_ne!(rows[0].uuid, rows[0].content_uuid);
        assert_eq!(rows[0].node_id, node.core.id.as_str());
        assert_eq!(rows[0].file_path, "src/lib.rs");
        assert_eq!(rows[0].coordinates, [0, 10, 1, 0, 1, 10]);
        assert_eq!((rows[0].start, rows[0].end), (c1.value(), i64::MAX));
        assert!(
            storage
                .snapshot_time(&node.core.scope, c1)
                .await
                .unwrap()
                .is_some()
        );
        (storage, node, rows)
    }

    async fn geometry_lifecycle_move(
        storage: &SqliteStorage,
        node: &Node,
        moved: bool,
    ) -> IngestCandidateApply {
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let content = geometry_content(storage, node).await;
        let published = storage
            .placement_history(&artifact(), &node.core.id, &content)
            .await
            .unwrap();
        assert_eq!(published.len(), 1);
        let mut effect = geometry_effect(node, c2);
        effect.target = hylla_storage::CandidatePlacementTarget::Existing(
            hylla_storage::CandidateGenerationGuard {
                node_id: node.core.id.clone(),
                expected_uuid: content.as_str().into(),
                expected_version_start: c1,
            },
        );
        effect.expected = Some(published[0].clone());
        if moved {
            effect.coordinates.start_byte = 20;
            effect.coordinates.end_byte = 30;
        }
        let mut request = candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d'));
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        request.geometry_effects.push(effect);
        request
    }

    async fn geometry_lifecycle_date_move(finalized: bool) {
        let (storage, node, before) = geometry_lifecycle_fixture().await;
        let c2 = Snapshot::committed(2).unwrap();
        assert!(
            storage
                .snapshot_time(&node.core.scope, c2)
                .await
                .unwrap()
                .is_none()
        );
        let identities = summary_lock_identity(&storage, &node).await;
        let request = geometry_lifecycle_move(&storage, &node, true).await;
        assert!(request.changes.nodes.is_empty() && request.changes.edges.is_empty());
        assert!(request.changes.evict_file_paths.is_empty());
        storage.apply_ingest_candidate(request).await.unwrap();
        if finalized {
            storage
                .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
                .await
                .unwrap();
        }
        assert_eq!(summary_lock_identity(&storage, &node).await, identities);
        let rows = geometry_lifecycle_rows(&storage).await;
        assert_eq!(rows.len(), 2);
        let mut closed = before[0].clone();
        closed.end = c2.value();
        assert_eq!(rows[0], closed);
        assert_ne!(rows[1].uuid, rows[0].uuid);
        assert_eq!(rows[1].content_uuid, before[0].content_uuid);
        assert_eq!(rows[1].node_id, before[0].node_id);
        assert_eq!(rows[1].file_path, before[0].file_path);
        assert_eq!(rows[1].coordinates, [20, 30, 1, 0, 1, 10]);
        assert_eq!((rows[1].start, rows[1].end), (c2.value(), i64::MAX));
        assert!(
            storage
                .snapshot_time(&node.core.scope, c2)
                .await
                .unwrap()
                .is_some(),
            "finite geometry endpoints must date snapshot c2; finalized={finalized}"
        );
    }

    #[tokio::test]
    async fn geometry_lifecycle_move_dates_finite_endpoints_at_tx1() {
        geometry_lifecycle_date_move(false).await;
    }

    #[tokio::test]
    async fn geometry_lifecycle_move_dates_finite_endpoints_after_finalize() {
        geometry_lifecycle_date_move(true).await;
    }

    #[tokio::test]
    async fn geometry_lifecycle_open_sentinel_is_never_dated() {
        let (storage, node, _) = geometry_lifecycle_fixture().await;
        let request = geometry_lifecycle_move(&storage, &node, true).await;
        storage.apply_ingest_candidate(request).await.unwrap();
        for finalized in [false, true] {
            if finalized {
                storage
                    .finalize_ingest_candidate(finalize_request(
                        Snapshot::committed(2).unwrap(),
                        digest('c'),
                        vec![2],
                    ))
                    .await
                    .unwrap();
            }
            assert!(
                storage
                    .snapshot_time(&node.core.scope, Snapshot::new(i64::MAX))
                    .await
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn geometry_lifecycle_noop_and_move_abandon_restore_physical_rows() {
        let (storage, node, before) = geometry_lifecycle_fixture().await;
        let identities = summary_lock_identity(&storage, &node).await;
        for moved in [false, true] {
            let request = geometry_lifecycle_move(&storage, &node, moved).await;
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap();
            let rows = geometry_lifecycle_rows(&storage).await;
            assert_eq!(rows.len(), if moved { 2 } else { 1 });
            if !moved {
                assert_eq!(rows, before);
            }
            assert!(
                !storage
                    .apply_ingest_candidate(request)
                    .await
                    .unwrap()
                    .newly_applied
            );
            storage
                .abandon_ingest_candidate(&artifact(), Snapshot::committed(2).unwrap())
                .await
                .unwrap();
            assert_eq!(geometry_lifecycle_rows(&storage).await, before);
            assert_eq!(summary_lock_identity(&storage, &node).await, identities);
        }
    }

    #[tokio::test]
    async fn geometry_lifecycle_summary_linked_owner_preserves_geometry() {
        let (storage, node, before) = geometry_lifecycle_fixture().await;
        let artifact = artifact();
        let owner = before[0].content_uuid.clone();
        let c2 = Snapshot::committed(2).unwrap();
        storage
            .conn
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                let owners = crate::placement::open_geometry_owners(
                    &tx,
                    "artifact",
                    artifact.artifact_id.as_str(),
                    artifact.branch.as_str(),
                )?;
                assert_eq!(owners, vec![owner.clone()]);
                tx.execute(
                    "UPDATE nodes SET version_end=?1 WHERE uuid=?2",
                    rusqlite::params![c2.value(), owner],
                )?;
                tx.execute(
                    "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                     version_start, version_end, content_source_version)
                 SELECT scope_kind, artifact_id, branch, node_id, kind, name,
                     ?1, NULL, version_start FROM nodes WHERE uuid=?2",
                    rusqlite::params![c2.value(), owner],
                )?;
                crate::placement::close_newly_retired_geometry(
                    &tx,
                    artifact.artifact_id.as_str(),
                    artifact.branch.as_str(),
                    &owners,
                )?;
                tx.commit()?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        assert_eq!(summary_lock_identity(&storage, &node).await.len(), 2);
        assert_eq!(geometry_lifecycle_rows(&storage).await, before);
    }

    #[tokio::test]
    async fn geometry_lifecycle_unrelated_historical_owner_is_not_swept() {
        let (storage, _node, before) = geometry_lifecycle_fixture().await;
        let c2 = Snapshot::committed(2).unwrap();
        let owner = before[0].content_uuid.clone();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET version_end=?1 WHERE uuid=?2",
                    rusqlite::params![c2.value(), owner],
                )?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        storage
            .advance_artifact_latest_version(&artifact(), c2)
            .await
            .unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let mut request = candidate_request(
            Some(c2),
            c3,
            vec![eligible_node("unrelated-clock", c3)],
            vec![],
            digest('c'),
            digest('d'),
        );
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage.apply_ingest_candidate(request).await.unwrap();
        assert_eq!(geometry_lifecycle_rows(&storage).await, before);
        storage
            .abandon_ingest_candidate(&artifact(), c3)
            .await
            .unwrap();
        assert_eq!(geometry_lifecycle_rows(&storage).await, before);
    }

    #[tokio::test]
    async fn geometry_lifecycle_multi_owner_uses_each_actual_endpoint() {
        let (storage, first, _) = geometry_lifecycle_fixture().await;
        let c2 = Snapshot::committed(2).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let c4 = Snapshot::committed(4).unwrap();
        let second = eligible_node("second-geometry-owner", c2);
        let mut request = candidate_request(
            Some(first.version.version_start),
            c2,
            vec![second.clone()],
            vec![],
            digest('c'),
            digest('d'),
        );
        request.geometry_effects.push(geometry_effect(&second, c2));
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage.apply_ingest_candidate(request).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        let before = geometry_lifecycle_rows(&storage).await;
        let mut closed_first = first.clone();
        closed_first.version.version_end = Some(c3);
        let mut closed_second = second.clone();
        closed_second.version.version_end = Some(c4);
        storage
            .apply(hylla_test_support::fixtures::make_changeset(
                first.core.scope.clone(),
                vec![closed_first, closed_second],
            ))
            .await
            .unwrap();
        let mut expected = before;
        for row in &mut expected {
            row.end = if row.node_id == first.core.id.as_str() {
                c3.value()
            } else {
                c4.value()
            };
        }
        assert_eq!(geometry_lifecycle_rows(&storage).await, expected);
    }

    #[tokio::test]
    async fn geometry_lifecycle_post_write_rollback_restores_rows_and_dates() {
        let (storage, node, before) = geometry_lifecycle_fixture().await;
        let c2 = Snapshot::committed(2).unwrap();
        let mut closed = node.clone();
        closed.version.version_end = Some(c2);
        let changes =
            hylla_test_support::fixtures::make_changeset(node.core.scope.clone(), vec![closed]);
        let expected = before[0].clone();
        storage
            .conn
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                crate::apply::write_prevalidated_batch(&tx, &changes, Some(c2))?;
                let end: i64 = tx.query_row(
                    "SELECT snapshot_end FROM placement_geometry WHERE uuid=?1",
                    [expected.uuid.as_str()],
                    |row| row.get(0),
                )?;
                assert_eq!(end, c2.value(), "control: retirement ran before rollback");
                tx.rollback()?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        assert_eq!(geometry_lifecycle_rows(&storage).await, before);
        assert!(
            storage
                .snapshot_time(&node.core.scope, c2)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(summary_lock_identity(&storage, &node).await[0].2, None);
    }

    async fn geometry_lifecycle_ordinary_close(route: &str) {
        let (storage, node, before) = geometry_lifecycle_fixture().await;
        let c2 = Snapshot::committed(2).unwrap();
        let mut changed = node.clone();
        let mut changes =
            hylla_test_support::fixtures::make_changeset(node.core.scope.clone(), vec![]);
        match route {
            "explicit" | "cas" => {
                changed.version.version_end = Some(c2);
                changes.nodes.push(changed);
            }
            "replacement" => {
                changed.version = SnapshotWindow::open(c2);
                changed.core.content = Some("changed own content".into());
                changes.nodes.push(changed);
            }
            "eviction" => {
                changes.nodes.push(eligible_node("surviving-clock", c2));
                changes
                    .evict_file_paths
                    .push(node.core.locator.as_ref().unwrap().file_path.clone());
            }
            _ => unreachable!(),
        }
        if route == "cas" {
            let expectation = hylla_storage::CasExpectation {
                node_id: node.core.id.clone(),
                expected_version_start: node.version.version_start,
                intent: hylla_storage::CasIntent::Retire {
                    anchors: [(
                        node.core.id.clone(),
                        hylla_storage::RetireAnchor {
                            expected_version_start: node.version.version_start,
                            expected_content_hash: node.core.content_fingerprint(),
                        },
                    )]
                    .into_iter()
                    .collect(),
                },
            };
            let mut stale = expectation.clone();
            if let hylla_storage::CasIntent::Retire { anchors } = &mut stale.intent {
                anchors
                    .get_mut(&node.core.id)
                    .unwrap()
                    .expected_content_hash =
                    hylla_model::HashHex::parse("0000000000000000").unwrap();
            }
            let epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
            let identities = summary_lock_identity(&storage, &node).await;
            assert_ne!(node.core.content_fingerprint().as_str(), "0000000000000000");
            assert!(matches!(
                storage.apply_cas(changes.clone(), stale).await,
                Err(SqliteError::CasDrift {
                    cause: hylla_storage::CasDriftCause::AnchorDrift,
                    ..
                })
            ));
            assert_eq!(geometry_lifecycle_rows(&storage).await, before);
            assert_eq!(summary_lock_identity(&storage, &node).await, identities);
            assert_eq!(
                storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
                epoch
            );
            storage
                .apply_cas(changes, expectation)
                .await
                .expect("correct Retire anchors must be accepted");
        } else {
            storage.apply(changes).await.unwrap();
        }
        let identities = summary_lock_identity(&storage, &node).await;
        assert_eq!(identities[0].0, before[0].content_uuid);
        assert_eq!(
            identities[0].2,
            Some(c2.value()),
            "control: node actually closed on {route}"
        );
        let mut expected = before;
        expected[0].end = c2.value();
        assert_eq!(
            geometry_lifecycle_rows(&storage).await,
            expected,
            "{route} must close only the retired content generation's geometry at its exact endpoint"
        );
    }

    #[tokio::test]
    async fn geometry_lifecycle_apply_same_start_explicit_close() {
        geometry_lifecycle_ordinary_close("explicit").await;
    }

    #[tokio::test]
    async fn geometry_lifecycle_apply_forward_replacement_close() {
        geometry_lifecycle_ordinary_close("replacement").await;
    }

    #[tokio::test]
    async fn geometry_lifecycle_apply_file_eviction_close() {
        geometry_lifecycle_ordinary_close("eviction").await;
    }

    #[tokio::test]
    async fn geometry_lifecycle_retire_cas_closes_geometry_after_stale_zero_effects() {
        geometry_lifecycle_ordinary_close("cas").await;
    }

    #[tokio::test]
    async fn geometry_initial_move_noop_replay_and_abandon_observe_uuid_windows() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let node = eligible_node("geometry", c1);
        let mut first = candidate_request(
            None,
            c1,
            vec![node.clone()],
            vec![],
            digest('a'),
            digest('b'),
        );
        first.geometry_effects.push(geometry_effect(&node, c1));
        storage.apply_ingest_candidate(first.clone()).await.unwrap();
        let content = geometry_content(&storage, &node).await;
        assert!(
            storage
                .placement_history(&artifact(), &node.core.id, &content)
                .await
                .unwrap()
                .is_empty()
        );
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let initial = storage
            .placement_history(&artifact(), &node.core.id, &content)
            .await
            .unwrap();
        assert_eq!(initial.len(), 1);
        assert_eq!(
            initial[0].placement.valid_during.as_snapshot(),
            SnapshotWindow::open(c1)
        );
        assert_ne!(initial[0].uuid, content);
        for moved in [false, true] {
            let mut next =
                candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d'));
            next.expected_mutation_epoch =
                storage.artifact_mutation_epoch(&artifact()).await.unwrap();
            let mut effect = geometry_effect(&node, c2);
            effect.target = hylla_storage::CandidatePlacementTarget::Existing(
                hylla_storage::CandidateGenerationGuard {
                    node_id: node.core.id.clone(),
                    expected_uuid: content.as_str().into(),
                    expected_version_start: c1,
                },
            );
            effect.expected = Some(initial[0].clone());
            if moved {
                effect.coordinates.start_byte = 20;
                effect.coordinates.end_byte = 30;
            }
            next.geometry_effects.push(effect);
            storage.apply_ingest_candidate(next.clone()).await.unwrap();
            let a = artifact();
            let id = node.core.id.clone();
            let generation = content.clone();
            let physical = storage
                .conn
                .with_read(move |conn| {
                    crate::placement::history_on(conn, &a, &id, &generation, false)
                })
                .await
                .unwrap();
            assert_eq!(physical.len(), if moved { 2 } else { 1 });
            assert_eq!(physical[0].uuid, initial[0].uuid);
            assert_eq!(
                physical[0].placement.valid_during.as_snapshot().version_end,
                moved.then_some(c2)
            );
            assert_eq!(
                storage
                    .placement_history(&artifact(), &node.core.id, &content)
                    .await
                    .unwrap(),
                initial
            );
            assert!(
                !storage
                    .apply_ingest_candidate(next)
                    .await
                    .unwrap()
                    .newly_applied
            );
            storage
                .abandon_ingest_candidate(&artifact(), c2)
                .await
                .unwrap();
            assert_eq!(
                storage
                    .placement_history(&artifact(), &node.core.id, &content)
                    .await
                    .unwrap(),
                initial
            );
        }
        let mut next = candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d'));
        next.expected_mutation_epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        let mut effect = geometry_effect(&node, c2);
        effect.target = hylla_storage::CandidatePlacementTarget::Existing(
            hylla_storage::CandidateGenerationGuard {
                node_id: node.core.id.clone(),
                expected_uuid: content.as_str().into(),
                expected_version_start: c1,
            },
        );
        effect.expected = Some(initial[0].clone());
        effect.coordinates.start_byte = 20;
        effect.coordinates.end_byte = 30;
        next.geometry_effects.push(effect);
        storage.apply_ingest_candidate(next).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        let moved = storage
            .placement_history(&artifact(), &node.core.id, &content)
            .await
            .unwrap();
        assert_eq!(moved.len(), 2);
        assert_eq!(moved[0].uuid, initial[0].uuid);
        assert_eq!(
            moved[0].placement.valid_during.as_snapshot().version_end,
            Some(c2)
        );
        assert_ne!(moved[1].uuid, initial[0].uuid);
        assert_eq!(moved[1].placement.geometry.start_byte, 20);
        assert_eq!(
            moved[1].placement.valid_during.as_snapshot(),
            SnapshotWindow::open(c2)
        );
    }

    #[tokio::test]
    async fn geometry_retirement_masks_then_publishes_close_without_replacing_uuid() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let mut node = eligible_node("geometry", c1);
        node.core.locator = Some(
            hylla_test_support::fixtures::make_located_node(
                &artifact(),
                "geometry",
                c1.value(),
                "0123456789abcdef",
            )
            .core
            .locator
            .unwrap(),
        );
        let mut first = candidate_request(
            None,
            c1,
            vec![node.clone()],
            vec![],
            digest('a'),
            digest('b'),
        );
        first.geometry_effects.push(geometry_effect(&node, c1));
        storage.apply_ingest_candidate(first).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let content = geometry_content(&storage, &node).await;
        let before = storage
            .placement_history(&artifact(), &node.core.id, &content)
            .await
            .unwrap();
        let mut retire = candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d'));
        retire.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        retire
            .changes
            .evict_file_paths
            .push(node.core.locator.as_ref().unwrap().file_path.clone());
        storage.apply_ingest_candidate(retire).await.unwrap();
        assert_eq!(
            storage
                .placement_history(&artifact(), &node.core.id, &content)
                .await
                .unwrap(),
            before
        );
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        let after = storage
            .placement_history(&artifact(), &node.core.id, &content)
            .await
            .unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].uuid, before[0].uuid);
        assert_eq!(
            after[0].placement.valid_during.as_snapshot().version_end,
            Some(c2)
        );
    }

    #[tokio::test]
    async fn geometry_existing_bad_guards_foreign_linked_and_drift_leave_history_unchanged() {
        for bad in 0..5 {
            let storage = SqliteStorage::open_in_memory().await.unwrap();
            storage.ensure_schema().await.unwrap();
            let c1 = Snapshot::committed(1).unwrap();
            let c2 = Snapshot::committed(2).unwrap();
            let node = eligible_node("geometry", c1);
            let mut first = candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![],
                digest('a'),
                digest('b'),
            );
            first.geometry_effects.push(geometry_effect(&node, c1));
            storage.apply_ingest_candidate(first).await.unwrap();
            storage
                .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
                .await
                .unwrap();
            let content = geometry_content(&storage, &node).await;
            let before = storage
                .placement_history(&artifact(), &node.core.id, &content)
                .await
                .unwrap();
            if bad == 4 {
                let uuid = content.as_str().to_owned();
                storage
                    .conn
                    .with_conn(move |conn| {
                        conn.execute(
                            "UPDATE nodes SET content_source_version=version_start WHERE uuid=?1",
                            [uuid.as_str()],
                        )?;
                        Ok::<_, SqliteError>(())
                    })
                    .await
                    .unwrap();
            }
            let mut next =
                candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d'));
            next.expected_mutation_epoch =
                storage.artifact_mutation_epoch(&artifact()).await.unwrap();
            let epoch = next.expected_mutation_epoch;
            let mut effect = geometry_effect(&node, c2);
            let mut guard = hylla_storage::CandidateGenerationGuard {
                node_id: node.core.id.clone(),
                expected_uuid: content.as_str().into(),
                expected_version_start: c1,
            };
            effect.expected = Some(before[0].clone());
            match bad {
                0 => guard.expected_uuid = "not-a-uuid".into(),
                1 => guard.node_id = eligible_node("foreign", c1).core.id,
                2 => effect.expected = None,
                3 => {
                    effect
                        .expected
                        .as_mut()
                        .unwrap()
                        .placement
                        .geometry
                        .start_byte = 1
                }
                4 => {}
                _ => unreachable!(),
            }
            effect.target = hylla_storage::CandidatePlacementTarget::Existing(guard);
            next.geometry_effects.push(effect);
            assert!(matches!(
                storage.apply_ingest_candidate(next).await,
                Err(SqliteError::PlacementConflict(_))
            ));
            assert_eq!(
                storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
                epoch
            );
            assert_eq!(
                storage
                    .ingest_checkpoint(&artifact())
                    .await
                    .unwrap()
                    .unwrap()
                    .candidate_snapshot,
                c1
            );
            let artifact = artifact();
            let id = node.core.id.clone();
            let observed = storage
                .conn
                .with_read(move |conn| {
                    crate::placement::history_on(conn, &artifact, &id, &content, false)
                })
                .await
                .unwrap();
            assert_eq!(observed, before);
        }
    }

    #[tokio::test]
    async fn geometry_overflow_and_bad_new_target_leave_candidate_unapplied() {
        for bad_target in [false, true] {
            let storage = SqliteStorage::open_in_memory().await.unwrap();
            storage.ensure_schema().await.unwrap();
            let c1 = Snapshot::committed(1).unwrap();
            let node = eligible_node("geometry", c1);
            let mut request = candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![],
                digest('a'),
                digest('b'),
            );
            let mut effect = geometry_effect(&node, c1);
            if bad_target {
                request.changes.nodes.clear();
            } else {
                effect.coordinates.end_byte = u64::MAX;
            }
            request.geometry_effects.push(effect);
            assert!(matches!(
                storage.apply_ingest_candidate(request).await,
                Err(SqliteError::PlacementConflict(_))
            ));
            assert!(
                storage
                    .ingest_checkpoint(&artifact())
                    .await
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
                0
            );
            let count: i64 = storage
                .conn
                .with_read(|conn| {
                    conn.query_row("SELECT count(uuid) FROM placement_geometry", [], |row| {
                        row.get(0)
                    })
                    .map_err(SqliteError::from)
                })
                .await
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    async fn geometry_physical_rows(storage: &SqliteStorage) -> Vec<(String, Vec<Vec<String>>)> {
        storage
            .conn
            .with_read(|conn| {
                let tables = conn
                    .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut result = Vec::new();
                for table in tables {
                    let quoted = table.replace('"', "\"\"");
                    let mut statement = conn.prepare(&format!("SELECT * FROM \"{quoted}\""))?;
                    let columns = statement.column_count();
                    let mut cursor = statement.query([])?;
                    let mut rows = Vec::new();
                    while let Some(row) = cursor.next()? {
                        rows.push(
                            (0..columns)
                                .map(|column| row.get_ref(column).map(|value| format!("{value:?}")))
                                .collect::<Result<Vec<_>, _>>()?,
                        );
                    }
                    rows.sort();
                    result.push((table, rows));
                }
                Ok::<_, SqliteError>(result)
            })
            .await
            .unwrap()
    }

    async fn geometry_assert_refusal(
        storage: &SqliteStorage,
        request: IngestCandidateApply,
        detail: &str,
    ) {
        let before = geometry_physical_rows(storage).await;
        let geometry = geometry_lifecycle_rows(storage).await;
        let error = storage.apply_ingest_candidate(request).await.unwrap_err();
        assert!(
            matches!(error, SqliteError::PlacementConflict(ref got) if got == detail),
            "expected PlacementConflict({detail:?}), got {error:?}"
        );
        assert_eq!(geometry_physical_rows(storage).await, before);
        assert_eq!(geometry_lifecycle_rows(storage).await, geometry);
    }

    #[tokio::test]
    async fn geometry_validator_window_coordinates_are_independent() {
        for closed in [false, true] {
            let (storage, node, _) = geometry_lifecycle_fixture().await;
            let control = geometry_lifecycle_move(&storage, &node, true).await;
            let mut bad = control.clone();
            let start = if closed {
                bad.candidate
            } else {
                node.version.version_start
            };
            bad.geometry_effects[0].valid_during =
                hylla_model::PlacementWindow::snapshot(SnapshotWindow {
                    version_start: start,
                    version_end: closed.then(|| Snapshot::committed(3).unwrap()),
                })
                .unwrap();
            geometry_assert_refusal(
                &storage,
                bad,
                "geometry effect requires open candidate window",
            )
            .await;
            assert!(
                storage
                    .apply_ingest_candidate(control)
                    .await
                    .unwrap()
                    .newly_applied
            );
        }
    }

    #[tokio::test]
    async fn geometry_validator_new_target_requires_exact_node_not_open_sibling() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let at = Snapshot::committed(1).unwrap();
        let node = eligible_node("new-geometry-target", at);
        let mut request = candidate_request(
            None,
            at,
            vec![eligible_node("open-sibling", at)],
            vec![],
            digest('a'),
            digest('b'),
        );
        request.geometry_effects.push(geometry_effect(&node, at));
        geometry_assert_refusal(
            &storage,
            request.clone(),
            "new geometry target is not an open candidate node",
        )
        .await;
        request.changes.nodes.push(node);
        assert!(
            storage
                .apply_ingest_candidate(request)
                .await
                .unwrap()
                .newly_applied
        );
    }

    #[tokio::test]
    async fn geometry_validator_existing_target_replacement_is_not_coordinate_only() {
        let (storage, node, _) = geometry_lifecycle_fixture().await;
        let control = geometry_lifecycle_move(&storage, &node, true).await;
        let mut bad = control.clone();
        let mut replacement = node.clone();
        replacement.version = SnapshotWindow::open(bad.candidate);
        replacement.core.content = Some("replacement content".into());
        bad.changes.nodes.push(replacement);
        geometry_assert_refusal(&storage, bad, "invalid existing geometry generation guard").await;
        let mut mixed = control;
        mixed
            .changes
            .nodes
            .push(eligible_node("new-sibling", mixed.candidate));
        assert!(
            storage
                .apply_ingest_candidate(mixed)
                .await
                .unwrap()
                .newly_applied
        );
    }

    #[tokio::test]
    async fn geometry_validator_generation_between_base_and_candidate_is_refused() {
        let (storage, node, _) = geometry_lifecycle_fixture().await;
        let control = geometry_lifecycle_move(&storage, &node, true).await;
        let mut bad = control.clone();
        if let hylla_storage::CandidatePlacementTarget::Existing(guard) =
            &mut bad.geometry_effects[0].target
        {
            guard.expected_version_start = Snapshot::working(1, 1).unwrap();
        } else {
            unreachable!();
        }
        geometry_assert_refusal(&storage, bad, "invalid existing geometry generation guard").await;
        assert!(
            storage
                .apply_ingest_candidate(control)
                .await
                .unwrap()
                .newly_applied
        );
    }

    #[tokio::test]
    async fn geometry_validator_older_owner_remains_live_after_new_head() {
        let (storage, node, before) = geometry_lifecycle_fixture().await;
        let c2 = Snapshot::committed(2).unwrap();
        let mut advance = candidate_request(
            Some(node.version.version_start),
            c2,
            vec![eligible_node("head-only-sibling", c2)],
            vec![],
            digest('c'),
            digest('d'),
        );
        advance.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage.apply_ingest_candidate(advance).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let mut request = geometry_lifecycle_move(&storage, &node, true).await;
        request.expected_base = Some(c2);
        request.candidate = c3;
        request.request_digest = digest('e');
        request.geometry_effects[0].valid_during =
            hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(c3)).unwrap();
        assert!(
            storage
                .apply_ingest_candidate(request)
                .await
                .unwrap()
                .newly_applied
        );
        let rows = geometry_lifecycle_rows(&storage).await;
        assert_eq!(rows.len(), 2);
        let mut closed = before[0].clone();
        closed.end = c3.value();
        assert_eq!(rows[0], closed);
        assert_eq!(rows[1].content_uuid, before[0].content_uuid);
        assert_eq!(rows[1].coordinates, [20, 30, 1, 0, 1, 10]);
        assert_eq!((rows[1].start, rows[1].end), (c3.value(), i64::MAX));
    }

    #[tokio::test]
    async fn geometry_validator_retention_requires_matching_generation() {
        for retained in [false, true] {
            let (storage, nodes, mut request) = candidate_contract_fixture().await;
            let node = &nodes[if retained { 0 } else { 1 }];
            let mut effect = geometry_effect(node, request.candidate);
            effect.target = hylla_storage::CandidatePlacementTarget::Existing(
                candidate_generation(&storage, node).await,
            );
            request.geometry_effects.push(effect);
            if !retained {
                geometry_assert_refusal(
                    &storage,
                    request.clone(),
                    "existing geometry target will be retired",
                )
                .await;
                request
                    .retained_nodes
                    .push(hylla_storage::RetainedCandidateNode {
                        generation: candidate_generation(&storage, node).await,
                        file_path: "src/lib.rs".into(),
                        expected_own_content: node.core.own_content_fingerprint.clone().unwrap(),
                    });
            }
            assert!(
                storage
                    .apply_ingest_candidate(request)
                    .await
                    .unwrap()
                    .newly_applied
            );
            let rows = geometry_lifecycle_rows(&storage).await;
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].content_uuid,
                candidate_generation(&storage, node).await.expected_uuid
            );
            assert_eq!(rows[0].coordinates, [0, 10, 1, 0, 1, 10]);
            assert_eq!(rows[0].end, i64::MAX);
        }
    }

    #[tokio::test]
    async fn geometry_owners_exclude_working_owner_and_geometry_independently() {
        for (working_owner, working_geometry) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let (storage, _, before) = geometry_lifecycle_fixture().await;
            let owner = before[0].content_uuid.clone();
            let expected = owner.clone();
            storage
                .conn
                .with_conn(move |conn| {
                    let working = Snapshot::working(1, 1).unwrap().value();
                    if working_owner {
                        conn.execute(
                            "UPDATE nodes SET version_start=?1 WHERE uuid=?2",
                            rusqlite::params![working, owner],
                        )?;
                    }
                    if working_geometry {
                        conn.execute(
                            "UPDATE placement_geometry SET snapshot_start=?1 WHERE content_uuid=?2",
                            rusqlite::params![working, owner],
                        )?;
                    }
                    Ok::<_, SqliteError>(())
                })
                .await
                .unwrap();
            let before = geometry_physical_rows(&storage).await;
            let geometry = geometry_lifecycle_rows(&storage).await;
            let owners = storage
                .conn
                .with_read(move |conn| {
                    let a = artifact();
                    crate::placement::open_geometry_owners(
                        conn,
                        "artifact",
                        a.artifact_id.as_str(),
                        a.branch.as_str(),
                    )
                })
                .await
                .unwrap();
            assert_eq!(
                owners,
                if working_owner || working_geometry {
                    vec![]
                } else {
                    vec![expected]
                }
            );
            assert_eq!(geometry_physical_rows(&storage).await, before);
            assert_eq!(geometry_lifecycle_rows(&storage).await, geometry);
        }
    }

    #[tokio::test]
    async fn geometry_retirement_working_endpoint_is_not_committed_retirement() {
        for end in [
            Snapshot::working(1, 1).unwrap().value(),
            i64::MAX,
            Snapshot::committed(2).unwrap().value(),
        ] {
            let (storage, _, before) = geometry_lifecycle_fixture().await;
            let owner = before[0].content_uuid.clone();
            storage
                .conn
                .with_conn(move |conn| {
                    conn.execute(
                        "UPDATE nodes SET version_end=?1 WHERE uuid=?2",
                        rusqlite::params![end, owner],
                    )?;
                    Ok::<_, SqliteError>(())
                })
                .await
                .unwrap();
            let physical = geometry_physical_rows(&storage).await;
            let owner = before[0].content_uuid.clone();
            storage
                .conn
                .with_conn(move |conn| {
                    let a = artifact();
                    crate::placement::close_newly_retired_geometry(
                        conn,
                        a.artifact_id.as_str(),
                        a.branch.as_str(),
                        std::slice::from_ref(&owner),
                    )
                })
                .await
                .unwrap();
            let rows = geometry_lifecycle_rows(&storage).await;
            let mut expected = before;
            if end == Snapshot::committed(2).unwrap().value() {
                expected[0].end = end;
            } else {
                assert_eq!(geometry_physical_rows(&storage).await, physical);
            }
            assert_eq!(rows, expected);
        }
    }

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
            embeddings,
            retained_nodes: Vec::new(),
            geometry_effects: Vec::new(),
            authoritative_outbound_sources: Vec::new(),
            retained_summary_invalidations: Vec::new(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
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

    async fn node_windows(
        storage: &SqliteStorage,
        table: &str,
        node_id: &str,
    ) -> Vec<(i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT version_start, version_end FROM {table}
                     WHERE scope_kind = 'artifact' AND artifact_id = ?1
                       AND branch = ?2 AND node_id = ?3
                     ORDER BY version_start, version_end IS NOT NULL"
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

    async fn summary_rows(
        storage: &SqliteStorage,
        node: &Node,
    ) -> Vec<(String, i64, Option<i64>, Vec<u8>)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT uuid, version_start, version_end, embedding FROM node_embeddings
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND node_id = ?3 AND facet = 'summary' ORDER BY version_start",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    node.core.id.as_str(),
                ),
            )
            .await
            .unwrap();
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            found.push((
                row.get(0).unwrap(),
                row.get(1).unwrap(),
                row.get(2).unwrap(),
                row.get(3).unwrap(),
            ));
        }
        found
    }

    async fn submit_retained_summary(
        storage: &SqliteStorage,
        pending: &Node,
    ) -> Result<hylla_model::ApplyReport, SqliteError> {
        let mut completed = pending.clone();
        completed.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: pending
                .enrichment
                .as_ref()
                .map_or(1, |prior| prior.review_pass + 1),
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "fresh dependency context".into(),
        });
        storage
            .apply_enrichment_submit(
                hylla_test_support::fixtures::make_changeset(
                    pending.core.scope.clone(),
                    vec![completed],
                ),
                hylla_storage::CasExpectation {
                    node_id: pending.core.id.clone(),
                    expected_version_start: pending.version.version_start,
                    intent: hylla_storage::CasIntent::EnrichmentSubmit {
                        expected_content_fingerprint: pending.core.content_fingerprint(),
                        expected_prior_enrichment: pending.enrichment.clone(),
                        children: Default::default(),
                    },
                },
                vec![0.8, 0.1, 0.2],
            )
            .await
    }

    async fn insert_row(
        storage: &SqliteStorage,
        state: &str,
        payload_version: i64,
        receipt_seed: Vec<u8>,
        result_receipt: Option<Vec<u8>>,
    ) {
        let artifact = artifact();
        storage
            .conn
            .execute(
                "INSERT INTO ingest_checkpoints (
                    artifact_id, branch, candidate_snapshot, base_snapshot,
                    request_digest, write_digest, state, payload_version,
                    receipt_seed, nodes_written, edges_written, windows_closed,
                    files_evicted, embeddings_written,
                    embeddings_rejected_over_cap, result_receipt
                ) VALUES (
                    ?1, ?2, 2000000, 1000000, ?3, ?4, ?5, ?6, ?7,
                    3, 4, 5, 6, 7, 8, ?8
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
            let storage = SqliteStorage::open_local(&path).await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let first = SqliteStorage::open_local(&path)
            .await
            .expect("first handle");
        first
            .configure_embedding_dim(NonZeroU32::new(3).expect("dim"))
            .expect("configure first handle");
        first.ensure_schema().await.expect("schema");
        let second = SqliteStorage::open_local(&path)
            .await
            .expect("second handle");
        (dir, first, second)
    }

    async fn candidate_generation(
        storage: &SqliteStorage,
        node: &Node,
    ) -> hylla_storage::CandidateGenerationGuard {
        let mut rows = storage.conn.query(
            "SELECT uuid FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 \
             AND node_id=?3 AND version_start=?4 AND version_end IS NULL",
            (artifact().artifact_id.as_str(), artifact().branch.as_str(), node.core.id.as_str(), node.version.version_start.value()),
        ).await.unwrap();
        hylla_storage::CandidateGenerationGuard {
            node_id: node.core.id.clone(),
            expected_uuid: rows.next().await.unwrap().unwrap().get(0).unwrap(),
            expected_version_start: node.version.version_start,
        }
    }

    fn candidate_edge(from: &Node, to: &Node, relation: &str, at: Snapshot) -> Edge {
        Edge {
            scope: Scope::Artifact(artifact()),
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(relation.into()),
            algo_provenance: "contract@1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(at),
            span: None,
        }
    }

    async fn candidate_contract_fixture() -> (SqliteStorage, Vec<Node>, IngestCandidateApply) {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let nodes: Vec<_> = ["b", "c", "d", "e"]
            .into_iter()
            .map(|name| {
                let mut node = hylla_test_support::fixtures::make_located_node(
                    &artifact(),
                    name,
                    c1.value(),
                    "0123456789abcdef",
                );
                node.core.own_content_fingerprint = Some(
                    hylla_model::OwnContentFingerprint::from_unit_bytes(name.as_bytes()),
                );
                node
            })
            .collect();
        let writes = nodes
            .iter()
            .map(|node| embedding_write(node, vec![0.2, 0.3, 0.4]))
            .collect();
        let mut first =
            candidate_request(None, c1, nodes.clone(), writes, digest('a'), digest('b'));
        first.changes.edges = vec![
            candidate_edge(&nodes[0], &nodes[2], "calls", c1),
            candidate_edge(&nodes[0], &nodes[3], "references", c1),
            candidate_edge(&nodes[0], &nodes[2], "analogous-to", c1),
        ];
        storage.apply_ingest_candidate(first).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let mut next = at_epoch(
            candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d')),
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
        );
        next.changes.evict_file_paths.push("src/lib.rs".into());
        for node in [&nodes[0], &nodes[2], &nodes[3]] {
            next.retained_nodes
                .push(hylla_storage::RetainedCandidateNode {
                    generation: candidate_generation(&storage, node).await,
                    file_path: "src/lib.rs".into(),
                    expected_own_content: node.core.own_content_fingerprint.clone().unwrap(),
                });
        }
        next.authoritative_outbound_sources
            .push(candidate_generation(&storage, &nodes[0]).await);
        next.changes
            .edges
            .push(candidate_edge(&nodes[0], &nodes[2], "calls", c2));
        (storage, nodes, next)
    }

    async fn candidate_edge_rows(storage: &SqliteStorage) -> Vec<Vec<String>> {
        let mut rows = storage.conn.query("SELECT * FROM edges ORDER BY from_id,to_id,edge_family,relation_kind,version_start", ()).await.unwrap();
        let columns = rows.column_count();
        let mut result = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            result.push(
                (0..columns)
                    .map(|index| format!("{:?}", row.get_value(index).unwrap()))
                    .collect(),
            );
        }
        result
    }

    #[tokio::test]
    async fn candidate_retained_sibling_deletion_edges_replay_and_abandon() {
        let c1 = Snapshot::committed(1).unwrap().value();
        let c2 = Snapshot::committed(2).unwrap().value();
        let (storage, nodes, request) = candidate_contract_fixture().await;
        let original_rows: Vec<_> = database_dump(&storage)
            .await
            .into_iter()
            .filter(|(table, _)| ["nodes", "edges", "node_embeddings"].contains(&table.as_str()))
            .collect();
        let before_edges = candidate_edge_rows(&storage).await;
        let b_generation = candidate_generation(&storage, &nodes[0]).await;
        let before_vectors =
            node_windows(&storage, "node_embeddings", nodes[0].core.id.as_str()).await;
        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        assert!(applied.newly_applied);
        assert_eq!(
            candidate_generation(&storage, &nodes[0]).await,
            b_generation
        );
        assert_eq!(
            node_windows(&storage, "nodes", nodes[0].core.id.as_str()).await,
            vec![(c1, None)]
        );
        assert_eq!(
            node_windows(&storage, "nodes", nodes[1].core.id.as_str()).await,
            vec![(c1, Some(c2))]
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", nodes[1].core.id.as_str()).await,
            vec![(c1, Some(c2))]
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", nodes[0].core.id.as_str()).await,
            before_vectors
        );
        let mut edge_rows = storage
            .conn
            .query(
                "SELECT relation_kind,version_start,version_end FROM edges ORDER BY relation_kind",
                (),
            )
            .await
            .unwrap();
        let mut edges = Vec::new();
        while let Some(row) = edge_rows.next().await.unwrap() {
            edges.push((
                row.get::<String>(0).unwrap(),
                row.get::<i64>(1).unwrap(),
                row.get::<Option<i64>>(2).unwrap(),
            ));
        }
        assert_eq!(
            edges,
            vec![
                ("analogous-to".into(), c1, None),
                ("calls".into(), c1, None),
                ("references".into(), c1, Some(c2))
            ]
        );
        drop(edge_rows);
        let replay = storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint, applied.checkpoint);
        storage
            .abandon_ingest_candidate(&artifact(), request.candidate)
            .await
            .unwrap();
        assert_eq!(candidate_edge_rows(&storage).await, before_edges);
        let restored_rows: Vec<_> = database_dump(&storage)
            .await
            .into_iter()
            .filter(|(table, _)| ["nodes", "edges", "node_embeddings"].contains(&table.as_str()))
            .collect();
        assert_eq!(restored_rows, original_rows);
        for node in &nodes {
            assert_eq!(
                node_windows(&storage, "nodes", node.core.id.as_str()).await,
                vec![(c1, None)]
            );
            assert_eq!(
                node_windows(&storage, "node_embeddings", node.core.id.as_str()).await,
                vec![(c1, None)]
            );
        }
    }

    #[tokio::test]
    async fn candidate_authoritative_empty_set_retires_only_owned_edges() {
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        request.changes.edges.clear();
        storage.apply_ingest_candidate(request).await.unwrap();
        let mut rows = storage
            .conn
            .query(
                "SELECT relation_kind,version_end FROM edges ORDER BY relation_kind",
                (),
            )
            .await
            .unwrap();
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            found.push((
                row.get::<String>(0).unwrap(),
                row.get::<Option<i64>>(1).unwrap(),
            ));
        }
        let c2 = Snapshot::committed(2).unwrap().value();
        assert_eq!(
            found,
            vec![
                ("analogous-to".into(), None),
                ("calls".into(), Some(c2)),
                ("references".into(), Some(c2))
            ]
        );
        assert_eq!(
            candidate_generation(&storage, &nodes[0])
                .await
                .expected_version_start,
            Snapshot::committed(1).unwrap()
        );
    }

    #[tokio::test]
    async fn candidate_authoritative_target_change_closes_old_and_opens_new() {
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        request.changes.edges[0].to = nodes[3].core.id.clone();
        storage.apply_ingest_candidate(request).await.unwrap();
        let mut rows = storage.conn.query(
            "SELECT to_id,version_start,version_end FROM edges WHERE relation_kind='calls' ORDER BY version_start", ()).await.unwrap();
        let old = rows.next().await.unwrap().unwrap();
        assert_eq!(old.get::<String>(0).unwrap(), nodes[2].core.id.as_str());
        assert_eq!(
            old.get::<Option<i64>>(2).unwrap(),
            Some(Snapshot::committed(2).unwrap().value())
        );
        let new = rows.next().await.unwrap().unwrap();
        assert_eq!(new.get::<String>(0).unwrap(), nodes[3].core.id.as_str());
        assert_eq!(
            new.get::<i64>(1).unwrap(),
            Snapshot::committed(2).unwrap().value()
        );
        assert_eq!(new.get::<Option<i64>>(2).unwrap(), None);
        assert!(rows.next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn candidate_guards_refuse_drift_duplicates_foreign_and_unknown_without_effects() {
        for fault in 0..9 {
            let (storage, _nodes, mut request) = candidate_contract_fixture().await;
            match fault {
                0 => request.retained_nodes[0].generation.expected_uuid = "stale".into(),
                1 => {
                    request.retained_nodes[0].generation.expected_version_start =
                        Snapshot::committed(0).unwrap()
                }
                2 => {
                    request.retained_nodes[0].expected_own_content =
                        hylla_model::OwnContentFingerprint::from_unit_bytes(b"changed")
                }
                3 => request
                    .retained_nodes
                    .push(request.retained_nodes[0].clone()),
                4 => request.retained_nodes[0].file_path = "foreign.rs".into(),
                5 => request
                    .authoritative_outbound_sources
                    .push(request.authoritative_outbound_sources[0].clone()),
                6 => request.authoritative_outbound_sources[0].expected_uuid = "foreign".into(),
                7 => {
                    request.changes.edges[0].to = hylla_model::NodeIdBuilder::new(&artifact())
                        .segment("absent")
                        .build();
                }
                _ => {
                    storage
                        .conn
                        .execute(
                            "UPDATE nodes SET own_content_fingerprint=NULL WHERE node_id=?1",
                            [request.retained_nodes[0].generation.node_id.as_str()],
                        )
                        .await
                        .unwrap();
                }
            }
            let before = retained_guard_capture(&storage).await;
            assert!(
                storage.apply_ingest_candidate(request).await.is_err(),
                "fault {fault}"
            );
            assert_eq!(
                retained_guard_capture(&storage).await,
                before,
                "fault {fault}"
            );
        }
    }

    #[tokio::test]
    async fn candidate_authoritative_metadata_reopens_and_unchanged_edges_keep_uuid() {
        let c1 = Snapshot::committed(1).unwrap().value();
        let c2 = Snapshot::committed(2).unwrap().value();
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        let mut unchanged = storage
            .conn
            .query("SELECT uuid FROM edges WHERE relation_kind='calls'", ())
            .await
            .unwrap();
        let uuid: String = unchanged.next().await.unwrap().unwrap().get(0).unwrap();
        drop(unchanged);
        request.changes.edges.push(candidate_edge(
            &nodes[0],
            &nodes[3],
            "references",
            request.candidate,
        ));
        request.changes.edges[1].confidence = 0.5;
        storage.apply_ingest_candidate(request).await.unwrap();
        let mut rows = storage
            .conn
            .query(
                "SELECT uuid,version_start,version_end FROM edges WHERE relation_kind='calls'",
                (),
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<String>(0).unwrap(), uuid);
        assert_eq!(row.get::<i64>(1).unwrap(), c1);
        assert_eq!(row.get::<Option<i64>>(2).unwrap(), None);
        assert!(rows.next().await.unwrap().is_none());
        drop(rows);
        let mut rows = storage.conn.query("SELECT version_start,version_end,confidence FROM edges WHERE relation_kind='references' ORDER BY version_start", ()).await.unwrap();
        let old = rows.next().await.unwrap().unwrap();
        assert_eq!(
            (
                old.get::<i64>(0).unwrap(),
                old.get::<Option<i64>>(1).unwrap()
            ),
            (c1, Some(c2))
        );
        let new = rows.next().await.unwrap().unwrap();
        assert_eq!(
            (
                new.get::<i64>(0).unwrap(),
                new.get::<Option<i64>>(1).unwrap()
            ),
            (c2, None)
        );
        assert_eq!(new.get::<f64>(2).unwrap(), 0.5);
    }

    async fn candidate_authority_rows(
        storage: &SqliteStorage,
        edge: &Edge,
    ) -> Vec<(String, i64, Option<i64>, f64)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT uuid, version_start, version_end, confidence FROM edges \
             WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 \
             AND from_id=?3 AND to_id=?4 AND edge_family=?5 AND relation_kind=?6 \
             ORDER BY version_start",
                rusqlite::params![
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    edge.from.as_str(),
                    edge.to.as_str(),
                    edge.edge_family.as_str(),
                    edge.relation_kind.as_deref().unwrap_or("")
                ],
            )
            .await
            .unwrap();
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            found.push((
                row.get(0).unwrap(),
                row.get(1).unwrap(),
                row.get(2).unwrap(),
                row.get(3).unwrap(),
            ));
        }
        found
    }

    async fn candidate_authority_control() {
        let (storage, nodes, request) = candidate_contract_fixture().await;
        let unchanged = request.changes.edges[0].clone();
        let before = candidate_authority_rows(&storage, &unchanged).await;
        assert_eq!(before.len(), 1);
        let generation = candidate_generation(&storage, &nodes[0]).await;
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("accepted owned-edge control");
        assert_eq!(candidate_authority_rows(&storage, &unchanged).await, before);
        assert_eq!(candidate_generation(&storage, &nodes[0]).await, generation);
    }

    async fn candidate_authority_seed_edge(storage: &SqliteStorage, edge: Edge) {
        let mut changes =
            hylla_test_support::fixtures::make_changeset(Scope::Artifact(artifact()), vec![]);
        changes.edges.push(edge.clone());
        storage
            .apply(changes)
            .await
            .expect("seed before candidate authority");
        let rows = candidate_authority_rows(storage, &edge).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].1, rows[0].2),
            (edge.version.version_start.value(), None)
        );
    }

    #[tokio::test]
    async fn candidate_authority_annotates_complete_set_is_accepted() {
        candidate_authority_control().await;
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        let unchanged = request.changes.edges[0].clone();
        let before = candidate_authority_rows(&storage, &unchanged).await;
        let generation = candidate_generation(&storage, &nodes[0]).await;
        let mut annotation = candidate_edge(&nodes[0], &nodes[2], "annotates", request.candidate);
        annotation.algo_provenance = "hylla-ingest.code_builder@0.1.0".into();
        request.changes.edges.push(annotation.clone());
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("builder annotation is ingest-owned");
        let rows = candidate_authority_rows(&storage, &annotation).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].1, rows[0].2, rows[0].3),
            (Snapshot::committed(2).unwrap().value(), None, 1.0)
        );
        assert_eq!(candidate_authority_rows(&storage, &unchanged).await, before);
        assert_eq!(candidate_generation(&storage, &nodes[0]).await, generation);
    }

    #[tokio::test]
    async fn candidate_authority_dropped_stored_annotates_retires() {
        candidate_authority_control().await;
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        let mut annotation = candidate_edge(
            &nodes[0],
            &nodes[2],
            "annotates",
            Snapshot::committed(1).unwrap(),
        );
        annotation.algo_provenance = "hylla-ingest.code_builder@0.1.0".into();
        candidate_authority_seed_edge(&storage, annotation.clone()).await;
        let before = candidate_authority_rows(&storage, &annotation).await;
        let unchanged = request.changes.edges[0].clone();
        let unchanged_before = candidate_authority_rows(&storage, &unchanged).await;
        let generation = candidate_generation(&storage, &nodes[0]).await;
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("accepted complete authority without annotation");
        assert_eq!(
            candidate_authority_rows(&storage, &annotation).await,
            vec![(
                before[0].0.clone(),
                Snapshot::committed(1).unwrap().value(),
                Some(Snapshot::committed(2).unwrap().value()),
                1.0
            )]
        );
        assert_eq!(
            candidate_authority_rows(&storage, &unchanged).await,
            unchanged_before
        );
        assert_eq!(candidate_generation(&storage, &nodes[0]).await, generation);
    }

    #[tokio::test]
    async fn candidate_authority_supplemental_expresses_is_accepted_and_not_retired() {
        candidate_authority_control().await;
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        let c1 = Snapshot::committed(1).unwrap();
        let mut concept =
            hylla_test_support::fixtures::make_node(&artifact(), "concept-target", c1.value());
        concept.core.id = hylla_model::NodeIdBuilder::new(&hylla_model::corpus_concept_namespace())
            .segment("candidate-authority-concept")
            .build();
        concept.core.scope = Scope::Corpus;
        concept.core.kind = "concept.Concept".into();
        concept.core.content = Some("a real corpus concept target".into());
        storage
            .apply(hylla_test_support::fixtures::make_changeset(
                Scope::Corpus,
                vec![concept.clone()],
            ))
            .await
            .expect("persist corpus concept endpoint");
        let mut membership = candidate_edge(&nodes[0], &concept, "expresses", c1);
        membership.algo_provenance = "human-curated".into();
        candidate_authority_seed_edge(&storage, membership.clone()).await;
        let membership_before = candidate_authority_rows(&storage, &membership).await;
        let unchanged = request.changes.edges[0].clone();
        let unchanged_before = candidate_authority_rows(&storage, &unchanged).await;
        let generation = candidate_generation(&storage, &nodes[0]).await;
        membership.version = SnapshotWindow::open(request.candidate);
        request.changes.edges.push(membership.clone());
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("supplemental member-to-concept edge is valid");
        assert_eq!(
            candidate_authority_rows(&storage, &unchanged).await,
            unchanged_before
        );
        assert_eq!(candidate_generation(&storage, &nodes[0]).await, generation);
        let after = candidate_authority_rows(&storage, &membership).await;
        assert_eq!(after, membership_before);
        storage
            .finalize_ingest_candidate(finalize_request(
                request.candidate,
                request.request_digest.clone(),
                vec![2],
            ))
            .await
            .unwrap();
        let mut next = at_epoch(
            candidate_request(
                Some(request.candidate),
                Snapshot::committed(3).unwrap(),
                vec![],
                vec![],
                digest('e'),
                digest('f'),
            ),
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
        );
        next.authoritative_outbound_sources
            .push(candidate_generation(&storage, &nodes[0]).await);
        storage
            .apply_ingest_candidate(next)
            .await
            .expect("omitted supplemental edge is not ingest retirement");
        assert_eq!(candidate_authority_rows(&storage, &membership).await, after);
        assert_eq!(
            (membership_before[0].1, membership_before[0].2),
            (c1.value(), None)
        );
        assert_eq!(candidate_generation(&storage, &nodes[0]).await, generation);
    }

    #[tokio::test]
    async fn candidate_authority_closed_supplemental_restatement_is_not_skipped() {
        candidate_authority_control().await;
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let mut supplemental = candidate_edge(&nodes[0], &nodes[2], "analogous-to", c1);
        supplemental.algo_provenance = "human-curated".into();
        candidate_authority_seed_edge(&storage, supplemental.clone()).await;
        let before = candidate_authority_rows(&storage, &supplemental).await;
        assert_eq!(before.len(), 1);
        assert_eq!((before[0].1, before[0].2), (c1.value(), None));
        supplemental.version = SnapshotWindow {
            version_start: request.candidate,
            version_end: Some(c3),
        };
        request.changes.edges.push(supplemental.clone());
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("explicit closed supplemental restatement is valid");
        let after = candidate_authority_rows(&storage, &supplemental).await;
        assert_eq!(
            after.len(),
            2,
            "closed restatement must not be mistaken for unchanged open edge"
        );
        assert_eq!(
            (after[0].1, after[0].2),
            (c1.value(), Some(request.candidate.value()))
        );
        assert_eq!(
            (after[1].1, after[1].2),
            (request.candidate.value(), Some(c3.value()))
        );
        assert_eq!(applied.checkpoint.apply_report.edges_written, 1);
    }

    #[tokio::test]
    async fn candidate_authority_supplemental_endpoints_refuse_absent_and_foreign_scopes() {
        candidate_authority_control().await;
        for incoming in [false, true] {
            for fault in 0..11 {
                let (storage, nodes, mut request) = candidate_contract_fixture().await;
                let corpus_id =
                    hylla_model::NodeIdBuilder::new(&hylla_model::corpus_concept_namespace())
                        .segment("endpoint-control")
                        .build();
                let foreign_artifact =
                    ArtifactRef::new("github.com/hylla-io/foreign", "main").unwrap();
                let foreign_branch =
                    ArtifactRef::new(artifact().artifact_id.as_str(), "mainline").unwrap();
                let local_id = hylla_model::NodeIdBuilder::new(&artifact())
                    .segment("endpoint-control")
                    .build();
                let (id, raw_scope) = match fault {
                    0 => (local_id, None),
                    1 => (corpus_id, None),
                    2 => (
                        hylla_model::NodeIdBuilder::new(&foreign_artifact)
                            .segment("endpoint-control")
                            .build(),
                        Some(Scope::Artifact(foreign_artifact)),
                    ),
                    3 => (
                        hylla_model::NodeIdBuilder::new(&foreign_branch)
                            .segment("endpoint-control")
                            .build(),
                        Some(Scope::Artifact(foreign_branch)),
                    ),
                    4 => (local_id, Some(Scope::Artifact(foreign_artifact))),
                    5 => (local_id, Some(Scope::Artifact(foreign_branch))),
                    6 => (local_id, Some(Scope::Corpus)),
                    7 => (corpus_id, Some(Scope::Artifact(artifact()))),
                    8 => (corpus_id, Some(Scope::Corpus)),
                    9 => (
                        hylla_model::NodeIdBuilder::new(
                            &ArtifactRef::new("__corpus__", "concepts-other").unwrap(),
                        )
                        .segment("endpoint-control")
                        .build(),
                        Some(Scope::Corpus),
                    ),
                    _ => (
                        corpus_id,
                        Some(Scope::Artifact(hylla_model::corpus_concept_namespace())),
                    ),
                };
                if let Some(scope) = raw_scope {
                    let (kind, artifact_id, branch) = crate::scope_columns(&scope);
                    storage.conn.execute(
                        "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end) \
                         VALUES (?1,?2,?3,?4,'concept.Concept','endpoint-control',?5,?6)",
                        rusqlite::params![kind, artifact_id, branch, id.as_str(),
                            Snapshot::committed(1).unwrap().value(),
                            (fault == 8).then_some(request.candidate.value())],
                    ).await.unwrap();
                }
                let mut supplemental =
                    candidate_edge(&nodes[0], &nodes[2], "expresses", request.candidate);
                if incoming {
                    supplemental.from = id;
                } else {
                    supplemental.to = id;
                }
                let expected_detail = format!(
                    "candidate edge endpoint is absent: from={} (survives={}), to={} (survives={})",
                    supplemental.from, !incoming, supplemental.to, incoming,
                );
                request.changes.edges.push(supplemental);
                let before = retained_guard_capture(&storage).await;
                let error = storage.apply_ingest_candidate(request).await.unwrap_err();
                assert!(
                    matches!(error, SqliteError::IngestCheckpointCorrupt { detail, .. }
                    if detail == expected_detail),
                    "fault {fault}, incoming {incoming}"
                );
                assert_eq!(
                    retained_guard_capture(&storage).await,
                    before,
                    "fault {fault}, incoming {incoming}"
                );
            }
        }
    }

    #[tokio::test]
    async fn candidate_authority_corpus_endpoint_uses_head_not_artifact_clock() {
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        let mut concept = hylla_test_support::fixtures::make_node(
            &artifact(),
            "concept-clock",
            Snapshot::committed(9).unwrap().value(),
        );
        concept.core.id = hylla_model::NodeIdBuilder::new(&hylla_model::corpus_concept_namespace())
            .segment("concept-clock")
            .build();
        concept.core.scope = Scope::Corpus;
        concept.core.kind = "concept.Concept".into();
        storage
            .apply(hylla_test_support::fixtures::make_changeset(
                Scope::Corpus,
                vec![concept.clone()],
            ))
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_node(&Scope::Corpus, &concept.core.id)
                .await
                .unwrap(),
            concept
        );
        let membership = candidate_edge(&nodes[0], &concept, "expresses", request.candidate);
        request.changes.edges.push(membership.clone());
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("corpus HEAD is independent of the artifact snapshot");
        assert_eq!(
            candidate_authority_rows(&storage, &membership).await.len(),
            1
        );
    }

    #[tokio::test]
    async fn candidate_authority_closed_owned_edge_is_refused_without_effects() {
        let (storage, _, mut request) = candidate_contract_fixture().await;
        request.changes.edges[0].version.version_end = Some(Snapshot::committed(3).unwrap());
        let before = retained_guard_capture(&storage).await;
        let error = storage.apply_ingest_candidate(request).await.unwrap_err();
        assert!(
            matches!(error, SqliteError::IngestCheckpointCorrupt { detail, .. }
            if detail == "authoritative outbound set contains a closed owned edge")
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
    }

    #[tokio::test]
    async fn candidate_authority_without_retention_or_eviction_updates_only_edges() {
        candidate_authority_control().await;
        let (storage, nodes, mut request) = candidate_contract_fixture().await;
        request.retained_nodes.clear();
        request.changes.evict_file_paths.clear();
        assert!(request.changes.nodes.is_empty());
        let generations = futures::future::join_all(
            nodes
                .iter()
                .map(|node| candidate_generation(&storage, node)),
        )
        .await;
        let unchanged = request.changes.edges[0].clone();
        let unchanged_before = candidate_authority_rows(&storage, &unchanged).await;
        let dropped = candidate_edge(
            &nodes[0],
            &nodes[3],
            "references",
            Snapshot::committed(1).unwrap(),
        );
        let dropped_before = candidate_authority_rows(&storage, &dropped).await;
        let metadata = candidate_edge(
            &nodes[0],
            &nodes[2],
            "imports",
            Snapshot::committed(1).unwrap(),
        );
        candidate_authority_seed_edge(&storage, metadata.clone()).await;
        let metadata_before = candidate_authority_rows(&storage, &metadata).await;
        let mut updated = metadata.clone();
        updated.version = SnapshotWindow::open(request.candidate);
        updated.confidence = 0.5;
        let added = candidate_edge(&nodes[0], &nodes[3], "calls", request.candidate);
        request.changes.edges.extend([updated, added.clone()]);
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("authority does not require retention or eviction");
        let c1 = Snapshot::committed(1).unwrap().value();
        let c2 = Snapshot::committed(2).unwrap().value();
        assert_eq!(
            candidate_authority_rows(&storage, &unchanged).await,
            unchanged_before
        );
        assert_eq!(
            candidate_authority_rows(&storage, &dropped).await,
            vec![(dropped_before[0].0.clone(), c1, Some(c2), 1.0)]
        );
        let changed = candidate_authority_rows(&storage, &metadata).await;
        assert_eq!(changed.len(), 2);
        assert_eq!(
            changed[0],
            (metadata_before[0].0.clone(), c1, Some(c2), 1.0)
        );
        assert_eq!((changed[1].1, changed[1].2, changed[1].3), (c2, None, 0.5));
        assert_ne!(changed[1].0, changed[0].0);
        let new_rows = candidate_authority_rows(&storage, &added).await;
        assert_eq!(new_rows.len(), 1);
        assert_eq!(
            (new_rows[0].1, new_rows[0].2, new_rows[0].3),
            (c2, None, 1.0)
        );
        for (node, generation) in nodes.iter().zip(generations) {
            assert_eq!(candidate_generation(&storage, node).await, generation);
            assert_eq!(
                node_windows(&storage, "nodes", node.core.id.as_str()).await,
                vec![(c1, None)]
            );
        }
    }

    async fn retained_guard_store() -> (tempfile::TempDir, SqliteStorage, Node) {
        let dir = tempfile::tempdir().unwrap();
        let storage = SqliteStorage::open_local(dir.path().join("retained-guards.db"))
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let mut node = eligible_node("caller", c1);
        node.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "retained dependency context".into(),
        });
        let mut summary = embedding_write(&node, vec![0.4, 0.3, 0.2]);
        summary.facet = EmbeddingFacet::Summary;
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![embedding_write(&node, vec![0.2, 0.3, 0.4]), summary],
                digest('a'),
                digest('b'),
            ))
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        (dir, storage, node)
    }

    async fn retained_guard_capture(storage: &SqliteStorage) -> Vec<(String, Vec<Vec<String>>)> {
        let mut captured = database_dump(storage).await;
        for (table, order) in [
            (
                "retained_summary_invalidations",
                "scope_kind, artifact_id, branch, node_id, version_start, invalidated_at",
            ),
            (
                "summary_replacements_due",
                "scope_kind, artifact_id, branch, node_id, version_start, invalidated_at",
            ),
            ("structural_publications", "artifact_id, branch, snapshot"),
            ("summary_snapshot_sources", "artifact_id, branch, snapshot"),
        ] {
            let mut rows = storage
                .conn
                .query(&format!("SELECT * FROM {table} ORDER BY {order}"), ())
                .await
                .unwrap();
            let columns = rows.column_count();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                values.push(
                    (0..columns)
                        .map(|i| format!("{:?}", row.get_value(i).unwrap()))
                        .collect(),
                );
            }
            captured.push((table.to_owned(), values));
        }
        captured.push((
            "mutation_epoch".into(),
            vec![vec![
                storage
                    .artifact_mutation_epoch(&artifact())
                    .await
                    .unwrap()
                    .to_string(),
            ]],
        ));
        captured
    }

    async fn retained_guard_request(storage: &SqliteStorage, node: &Node) -> IngestCandidateApply {
        let mut request = at_epoch(
            candidate_request(
                Some(Snapshot::committed(1).unwrap()),
                Snapshot::committed(3).unwrap(),
                vec![],
                vec![],
                digest('c'),
                digest('d'),
            ),
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
        );
        request
            .retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(storage, node).await.expected_uuid,
                expected_version_start: node.version.version_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        request
    }

    fn assert_invalid_retained_target(error: SqliteError) {
        assert!(matches!(error,
            SqliteError::IngestCheckpointCorrupt { artifact: got, detail }
                if got == artifact() && detail == "invalid retained summary target"
        ));
    }

    async fn assert_retained_guard_control(
        storage: &SqliteStorage,
        node: &Node,
        request: IngestCandidateApply,
    ) {
        let before = summary_rows(storage, node).await;
        let durable_before = retained_guard_capture(storage).await;
        assert_eq!(before.len(), 1);
        assert!(
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap()
                .newly_applied
        );
        let durable_after = retained_guard_capture(storage).await;
        assert_eq!(
            table_rows(&durable_after, "edges"),
            table_rows(&durable_before, "edges")
        );
        assert_eq!(
            table_rows(&durable_after, "artifacts"),
            table_rows(&durable_before, "artifacts")
        );
        let after = summary_rows(storage, node).await;
        assert_eq!(after, before);
        assert_eq!(
            node_windows(storage, "nodes", node.core.id.as_str()).await,
            vec![(node.version.version_start.value(), None)]
        );
        assert_eq!(
            storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert!(
            storage
                .summary_replacement_due(
                    &node.core.scope,
                    &node.core.id,
                    node.version.version_start,
                    request.candidate,
                )
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn summary_replacement_reuses_content_and_reopens_self_edge_once() {
        let (_dir, storage, node) = summary_lock_store().await;
        let first = node.version.version_start;
        let second = Snapshot::committed(2).unwrap();
        summary_lock_submit(&storage, &node, "first").await.unwrap();
        let mut edge = contains_edge(&node, &node, second);
        edge.edge_family = EdgeFamily::DependsOn;
        edge.relation_kind = Some("calls".into());
        let mut request = candidate_request(
            Some(first),
            second,
            vec![eligible_node("unrelated", second)],
            vec![],
            digest('c'),
            digest('d'),
        );
        request.changes.edges.push(edge);
        request
            .retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(&storage, &node).await.expected_uuid,
                expected_version_start: first,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        summary_lock_publish(&storage, request).await;
        assert!(
            storage
                .summary_replacement_due(&node.core.scope, &node.core.id, first, second)
                .await
                .unwrap()
        );
        let stale = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        summary_lock_submit(&storage, &stale, "replacement")
            .await
            .unwrap();
        let successor = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(successor.core, node.core);
        let mut rows = storage
            .conn
            .query(
                "SELECT count(content), count(DISTINCT uuid) FROM nodes WHERE node_id=?1",
                [node.core.id.as_str()],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 1);
        assert_eq!(row.get::<i64>(1).unwrap(), 2);
        let mut rows = storage
            .conn
            .query(
                "SELECT count(*), count(DISTINCT uuid), sum(version_end IS NULL) FROM edges \
             WHERE from_id=?1 AND to_id=?1 AND relation_kind='calls'",
                [node.core.id.as_str()],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 2);
        assert_eq!(row.get::<i64>(1).unwrap(), 2);
        assert_eq!(row.get::<i64>(2).unwrap(), 1);
        assert_eq!(
            storage
                .snapshot_source_git_hash(&artifact(), successor.version.version_start)
                .await
                .unwrap(),
            Some(format!("{:040x}", second.value()))
        );
    }

    async fn summary_lock_publish(storage: &SqliteStorage, mut request: IngestCandidateApply) {
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        let mapping = SnapshotVersion {
            snapshot: request.candidate,
            version: Some(ReleaseStamp::semver_bitpack(request.candidate.value())),
            label: None,
            git_hash: Some(format!("{:040x}", request.candidate.value())),
        };
        request.publication_mapping = Some(mapping.clone());
        let mut finalize =
            finalize_request(request.candidate, request.request_digest.clone(), vec![1]);
        finalize.publication_mapping = Some(mapping);
        storage.apply_ingest_candidate(request).await.unwrap();
        storage.finalize_ingest_candidate(finalize).await.unwrap();
    }

    async fn summary_lock_store() -> (tempfile::TempDir, SqliteStorage, Node) {
        let dir = tempfile::tempdir().unwrap();
        let storage = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let node = eligible_node("summary-owner", c1);
        let dependency = eligible_node("dependency", c1);
        let mut request = candidate_request(
            None,
            c1,
            vec![node.clone(), dependency.clone()],
            vec![],
            digest('a'),
            digest('b'),
        );
        let mut calls = contains_edge(&node, &dependency, c1);
        calls.edge_family = EdgeFamily::DependsOn;
        calls.relation_kind = Some("calls".into());
        request.changes.edges.push(calls);
        summary_lock_publish(&storage, request).await;
        (dir, storage, node)
    }

    async fn summary_lock_identity(
        storage: &SqliteStorage,
        node: &Node,
    ) -> Vec<(String, i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT uuid, version_start, version_end FROM nodes WHERE scope_kind='artifact' \
             AND artifact_id=?1 AND branch=?2 AND node_id=?3 ORDER BY version_start",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    node.core.id.as_str(),
                ),
            )
            .await
            .unwrap();
        let mut identities = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            identities.push((
                row.get(0).unwrap(),
                row.get(1).unwrap(),
                row.get(2).unwrap(),
            ));
        }
        identities
    }

    async fn summary_lock_submit(
        storage: &SqliteStorage,
        prior: &Node,
        text: &str,
    ) -> Result<ApplyReport, SqliteError> {
        summary_lock_submit_vector(storage, prior, text, vec![0.8, 0.1, 0.2]).await
    }

    async fn summary_lock_submit_vector(
        storage: &SqliteStorage,
        prior: &Node,
        text: &str,
        vector: Vec<f32>,
    ) -> Result<ApplyReport, SqliteError> {
        let mut completed = prior.clone();
        completed.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: prior
                .enrichment
                .as_ref()
                .map_or(1, |value| value.review_pass + 1),
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: text.into(),
        });
        storage
            .apply_enrichment_submit(
                hylla_test_support::fixtures::make_changeset(
                    prior.core.scope.clone(),
                    vec![completed],
                ),
                hylla_storage::CasExpectation {
                    node_id: prior.core.id.clone(),
                    expected_version_start: prior.version.version_start,
                    intent: hylla_storage::CasIntent::EnrichmentSubmit {
                        expected_content_fingerprint: prior.core.content_fingerprint(),
                        expected_prior_enrichment: prior.enrichment.clone(),
                        children: Default::default(),
                    },
                },
                vector,
            )
            .await
    }

    async fn replacement_repro_due(storage: &SqliteStorage, nodes: &[Node]) {
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let mut dependency = eligible_node("dependency", c2);
        dependency.core.content = Some("changed dependency content".into());
        let mut request = candidate_request(
            Some(c1),
            c2,
            vec![dependency],
            vec![],
            digest('c'),
            digest('d'),
        );
        for node in nodes {
            request.retained_summary_invalidations.push(
                hylla_storage::RetainedSummaryInvalidation {
                    node_id: node.core.id.clone(),
                    expected_uuid: candidate_generation(storage, node).await.expected_uuid,
                    expected_version_start: node.version.version_start,
                    expected_content_fingerprint: node.core.content_fingerprint(),
                },
            );
        }
        summary_lock_publish(storage, request).await;
        for node in nodes {
            assert!(
                storage
                    .summary_replacement_due(
                        &node.core.scope,
                        &node.core.id,
                        node.version.version_start,
                        c2,
                    )
                    .await
                    .unwrap()
            );
        }
    }

    fn replacement_repro_submit(
        prior: &Node,
        child: Option<&Node>,
        text: &str,
    ) -> (hylla_model::ChangeSet, hylla_storage::CasExpectation) {
        let mut completed = prior.clone();
        let mut enrichment = prior.enrichment.clone().expect("accepted predecessor");
        enrichment.review_pass += 1;
        enrichment.summary = text.into();
        completed.enrichment = Some(enrichment);
        let mut children = std::collections::BTreeMap::new();
        if let Some(child) = child {
            children.insert(
                child.core.id.clone(),
                hylla_storage::traits::EnrichmentChildAnchor {
                    expected_version_start: child.version.version_start,
                    expected_content_hash: child.core.content_fingerprint(),
                    expected_prior_enrichment: child.enrichment.clone(),
                },
            );
        }
        (
            hylla_test_support::fixtures::make_changeset(prior.core.scope.clone(), vec![completed]),
            hylla_storage::CasExpectation {
                node_id: prior.core.id.clone(),
                expected_version_start: prior.version.version_start,
                intent: hylla_storage::CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint: prior.core.content_fingerprint(),
                    expected_prior_enrichment: prior.enrichment.clone(),
                    children,
                },
            },
        )
    }

    #[tokio::test]
    async fn replacement_repro_cas_without_summary_vector_refuses_atomically() {
        let (dir, storage, node) = summary_lock_store().await;
        summary_lock_submit(&storage, &node, "accepted S1")
            .await
            .unwrap();
        assert_eq!(summary_rows(&storage, &node).await.len(), 1);
        replacement_repro_due(&storage, std::slice::from_ref(&node)).await;
        let prior = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        let before = retained_guard_capture(&storage).await;
        let (changes, expectation) = replacement_repro_submit(&prior, None, "vectorless S2");
        let outcome = storage.apply_cas(changes, expectation).await;
        assert!(
            matches!(outcome, Err(SqliteError::CasDrift { .. })),
            "the vectorless CAS door must refuse an otherwise valid replacement: {outcome:?}"
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(retained_guard_capture(&reopened).await, before);
        reopened
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        summary_lock_submit_vector(&reopened, &prior, "vector-bearing S2", vec![0.2, 0.6, 0.9])
            .await
            .unwrap();
        let rows = summary_rows(&reopened, &node).await;
        assert_eq!(rows.len(), 2);
        assert!(rows[0].2.is_some());
        assert!(rows[1].2.is_none());
        assert_ne!(rows[0].3, rows[1].3);
    }

    #[tokio::test]
    async fn mapping_free_source_survives_checkpoint_replacement_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("publication-ledger.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let c4 = Snapshot::committed(4).unwrap();
        let c6 = Snapshot::committed(6).unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let mut node = eligible_node("document.md", c1);
        node.core.kind = "document.Markdown".into();
        let dependency = eligible_node("dependency", c1);
        let mut first = candidate_request(
            None,
            c1,
            vec![node.clone(), dependency.clone()],
            vec![],
            digest('a'),
            digest('b'),
        );
        let mut depends = contains_edge(&node, &dependency, c1);
        depends.edge_family = EdgeFamily::DependsOn;
        depends.relation_kind = Some("references".into());
        first.changes.edges.push(depends);
        storage.apply_ingest_candidate(first).await.unwrap();
        let a = artifact();
        storage
            .conn
            .with_conn(move |conn| {
                assert!(matches!(
                    crate::mapping::record_summary_source(
                        conn,
                        &a,
                        &hylla_storage::SummarySnapshotSource {
                            snapshot: c2,
                            source_snapshot: c1
                        }
                    ),
                    Err(SqliteError::SnapshotVersionConflict { .. })
                ));
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            storage
                .summary_snapshot_sources(&artifact())
                .await
                .unwrap()
                .is_empty()
        );
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        summary_lock_submit(&storage, &node, "Markdown S1")
            .await
            .unwrap();

        let mut expected_sources = Vec::new();
        let mut history = vec![(c1, "Markdown S1")];
        for (structural, request_token, write_token, text) in
            [(c2, 'c', 'd', "Markdown S2"), (c4, 'e', 'f', "Markdown S3")]
        {
            let head = storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version;
            let prior = storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .unwrap();
            let mut changed = eligible_node("dependency", structural);
            changed.core.content = Some(format!("dependency at {}", structural.value()));
            let mut next = candidate_request(
                Some(head),
                structural,
                vec![changed],
                vec![],
                digest(request_token),
                digest(write_token),
            );
            next.expected_mutation_epoch =
                storage.artifact_mutation_epoch(&artifact()).await.unwrap();
            next.retained_summary_invalidations
                .push(hylla_storage::RetainedSummaryInvalidation {
                    node_id: prior.core.id.clone(),
                    expected_uuid: candidate_generation(&storage, &prior).await.expected_uuid,
                    expected_version_start: prior.version.version_start,
                    expected_content_fingerprint: prior.core.content_fingerprint(),
                });
            storage.apply_ingest_candidate(next).await.unwrap();
            storage
                .finalize_ingest_candidate(finalize_request(
                    structural,
                    digest(request_token),
                    vec![1],
                ))
                .await
                .unwrap();
            assert_eq!(
                storage
                    .get_artifact(&artifact())
                    .await
                    .unwrap()
                    .latest_version,
                structural
            );
            assert!(
                storage
                    .summary_replacement_due(
                        &prior.core.scope,
                        &prior.core.id,
                        prior.version.version_start,
                        structural,
                    )
                    .await
                    .unwrap()
            );
            let awaiting = storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .unwrap();
            summary_lock_submit(&storage, &awaiting, text)
                .await
                .unwrap();
            let publication = storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version;
            assert_eq!(
                publication,
                Snapshot::committed(structural.band() + 1).unwrap()
            );
            assert_eq!(
                storage
                    .get_node(&node.core.scope, &node.core.id)
                    .await
                    .unwrap()
                    .version
                    .version_start,
                publication
            );
            expected_sources.push(hylla_storage::SummarySnapshotSource {
                snapshot: publication,
                source_snapshot: structural,
            });
            assert_eq!(
                storage.summary_snapshot_sources(&artifact()).await.unwrap(),
                expected_sources
            );
            history.push((publication, text));
        }
        let head = storage
            .get_artifact(&artifact())
            .await
            .unwrap()
            .latest_version;
        let mut next = candidate_request(
            Some(head),
            c6,
            vec![eligible_node("later.md", c6)],
            vec![],
            digest('1'),
            digest('2'),
        );
        next.expected_mutation_epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage.apply_ingest_candidate(next).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c6, digest('1'), vec![6]))
            .await
            .unwrap();
        drop(storage);
        let reopened = SqliteStorage::open_local(&path).await.unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(
            reopened
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c6
        );
        assert_eq!(
            reopened
                .summary_snapshot_sources(&artifact())
                .await
                .unwrap(),
            expected_sources
        );
        assert!(
            reopened
                .snapshot_versions(&artifact())
                .await
                .unwrap()
                .is_empty()
        );
        for snapshot in history
            .iter()
            .map(|(snapshot, _)| *snapshot)
            .chain([c2, c4, c6])
        {
            assert_eq!(
                reopened
                    .snapshot_source_git_hash(&artifact(), snapshot)
                    .await
                    .unwrap(),
                None
            );
        }
        for (snapshot, text) in &history {
            assert_eq!(
                reopened
                    .get_node_at(&node.core.scope, &node.core.id, *snapshot)
                    .await
                    .unwrap()
                    .enrichment
                    .unwrap()
                    .summary,
                *text
            );
        }
        assert_eq!(
            reopened
                .get_node(&node.core.scope, &node.core.id)
                .await
                .unwrap()
                .enrichment
                .unwrap()
                .summary,
            "Markdown S3"
        );
        let vectors = summary_rows(&reopened, &node).await;
        assert_eq!(vectors.len(), history.len());
        for (index, (snapshot, _)) in history.iter().enumerate() {
            assert_eq!(
                (vectors[index].1, vectors[index].2),
                (
                    snapshot.value(),
                    history.get(index + 1).map(|(next, _)| next.value())
                )
            );
        }
    }

    #[tokio::test]
    async fn replacement_forward_cas_without_vector_refuses_atomically() {
        let (dir, storage, node) = summary_lock_store().await;
        summary_lock_submit(&storage, &node, "accepted S1")
            .await
            .unwrap();
        replacement_repro_due(&storage, std::slice::from_ref(&node)).await;
        let prior = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        let before = retained_guard_capture(&storage).await;
        let (changes, expectation) = replacement_repro_submit(&prior, None, "vectorless S2");
        assert!(matches!(
            storage.apply_cas_forward(changes, expectation).await,
            Err(SqliteError::CasDrift {
                cause: hylla_storage::CasDriftCause::MalformedIntent,
                ..
            })
        ));
        assert_eq!(retained_guard_capture(&storage).await, before);
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(retained_guard_capture(&reopened).await, before);
        reopened
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        summary_lock_submit(&reopened, &prior, "vector-bearing S2")
            .await
            .unwrap();
    }

    async fn replacement_repro_parent_child() -> (tempfile::TempDir, SqliteStorage, Node, Node) {
        let dir = tempfile::tempdir().unwrap();
        let storage = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let mut child = eligible_node("summary-owner", c1);
        child.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "child S1".into(),
        });
        let mut parent = eligible_node("replacement-parent", c1);
        parent.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "parent S1".into(),
        });
        let mut vector = embedding_write(&parent, vec![0.3, 0.5, 0.7]);
        vector.facet = EmbeddingFacet::Summary;
        let mut child_vector = embedding_write(&child, vec![0.8, 0.1, 0.2]);
        child_vector.facet = EmbeddingFacet::Summary;
        let mut request = candidate_request(
            None,
            c1,
            vec![
                parent.clone(),
                child.clone(),
                eligible_node("dependency", c1),
            ],
            vec![vector, child_vector],
            digest('a'),
            digest('b'),
        );
        request
            .changes
            .edges
            .push(contains_edge(&parent, &child, c1));
        summary_lock_publish(&storage, request).await;
        replacement_repro_due(&storage, &[parent.clone(), child.clone()]).await;
        let child = storage
            .get_node(&child.core.scope, &child.core.id)
            .await
            .unwrap();
        let parent = storage
            .get_node(&parent.core.scope, &parent.core.id)
            .await
            .unwrap();
        (dir, storage, parent, child)
    }

    #[tokio::test]
    async fn replacement_repro_parent_storage_gate_refuses_pending_child() {
        let (_control_dir, control, parent, child) = replacement_repro_parent_child().await;
        summary_lock_submit(&control, &child, "fresh child S2")
            .await
            .unwrap();
        let fresh_child = control
            .get_node(&child.core.scope, &child.core.id)
            .await
            .unwrap();
        assert_eq!(
            fresh_child.enrichment.as_ref().unwrap().summary,
            "fresh child S2"
        );
        let (changes, expectation) =
            replacement_repro_submit(&parent, Some(&fresh_child), "fresh parent S2");
        control
            .apply_enrichment_submit(changes, expectation, vec![0.9, 0.2, 0.4])
            .await
            .unwrap();
        assert_eq!(
            control
                .get_node(&parent.core.scope, &parent.core.id)
                .await
                .unwrap()
                .enrichment
                .unwrap()
                .summary,
            "fresh parent S2"
        );

        let (dir, storage, parent, child) = replacement_repro_parent_child().await;
        assert_eq!(child.enrichment.as_ref().unwrap().summary, "child S1");
        let before = retained_guard_capture(&storage).await;
        let (changes, expectation) =
            replacement_repro_submit(&parent, Some(&child), "stale-grounded parent S2");
        let outcome = storage
            .apply_enrichment_submit(changes, expectation, vec![0.9, 0.2, 0.4])
            .await;
        assert!(
            matches!(outcome, Err(SqliteError::CasDrift { .. })),
            "a retained child summary is not fresh grounding while replacement is due: {outcome:?}"
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(retained_guard_capture(&reopened).await, before);
    }

    #[tokio::test]
    async fn replacement_repro_mapping_free_markdown_source_remains_valid() {
        let (_control_dir, control, mapped) = summary_lock_store().await;
        summary_lock_submit(&control, &mapped, "mapped S1")
            .await
            .unwrap();
        replacement_repro_due(&control, std::slice::from_ref(&mapped)).await;
        let mapped = control
            .get_node(&mapped.core.scope, &mapped.core.id)
            .await
            .unwrap();
        summary_lock_submit(&control, &mapped, "mapped S2")
            .await
            .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mapping-free-markdown.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let mut node = eligible_node("document.md", c1);
        node.core.kind = "document.Markdown".into();
        node.core.content = Some("# Local document\n\nGrounded Markdown content.".into());
        let dependency = eligible_node("dependency", c1);
        let mut first = candidate_request(
            None,
            c1,
            vec![node.clone(), dependency.clone()],
            vec![],
            digest('a'),
            digest('b'),
        );
        let mut depends = contains_edge(&node, &dependency, c1);
        depends.edge_family = EdgeFamily::DependsOn;
        depends.relation_kind = Some("references".into());
        first.changes.edges.push(depends);
        storage.apply_ingest_candidate(first).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        summary_lock_submit(&storage, &node, "Markdown S1")
            .await
            .unwrap();
        let mut changed = eligible_node("dependency", c2);
        changed.core.content = Some("changed Markdown dependency".into());
        let mut next = candidate_request(
            Some(c1),
            c2,
            vec![changed],
            vec![],
            digest('c'),
            digest('d'),
        );
        next.expected_mutation_epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        next.retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(&storage, &node).await.expected_uuid,
                expected_version_start: c1,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        storage.apply_ingest_candidate(next).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        assert!(
            storage
                .snapshot_versions(&artifact())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            storage
                .summary_replacement_due(&node.core.scope, &node.core.id, c1, c2)
                .await
                .unwrap()
        );
        let prior = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        summary_lock_submit_vector(&storage, &prior, "Markdown S2", vec![0.2, 0.6, 0.9])
            .await
            .expect("a finalized non-git source needs no invented release or git mapping");
        let publication = storage
            .get_artifact(&artifact())
            .await
            .unwrap()
            .latest_version;
        assert!(publication > c2);
        drop(storage);
        let reopened = SqliteStorage::open_local(&path).await.unwrap();
        reopened.ensure_schema().await.unwrap();
        assert!(
            reopened
                .snapshot_versions(&artifact())
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            reopened
                .snapshot_source_git_hash(&artifact(), publication)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            reopened
                .get_node(&node.core.scope, &node.core.id)
                .await
                .unwrap()
                .enrichment
                .unwrap()
                .summary,
            "Markdown S2"
        );
        assert_eq!(
            reopened
                .get_node_at(&node.core.scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment
                .unwrap()
                .summary,
            "Markdown S1"
        );
        let vectors = summary_rows(&reopened, &node).await;
        assert_eq!(vectors.len(), 2);
        assert_eq!(vectors[0].2, Some(publication.value()));
        assert_eq!((vectors[1].1, vectors[1].2), (publication.value(), None));
    }

    #[tokio::test]
    async fn summary_lock_1_late_first_summary_keeps_version_identity() {
        let (dir, storage, node) = summary_lock_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let before = summary_lock_identity(&storage, &node).await;
        assert!(
            storage
                .get_node_at(&node.core.scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment
                .is_none()
        );
        summary_lock_publish(
            &storage,
            candidate_request(
                Some(c1),
                c2,
                vec![eligible_node("unrelated", c2)],
                vec![],
                digest('c'),
                digest('d'),
            ),
        )
        .await;
        summary_lock_submit(&storage, &node, "S1").await.unwrap();
        assert_eq!(summary_lock_identity(&storage, &node).await, before);
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        let mappings = reopened.snapshot_versions(&artifact()).await.unwrap();
        assert_eq!(mappings.len(), 2);
        let source_hash = format!("{:040x}", c1.value());
        let resolved_c1 = mappings
            .iter()
            .find(|mapping| mapping.git_hash.as_deref() == Some(source_hash.as_str()))
            .unwrap()
            .snapshot;
        assert_eq!(resolved_c1, c1);
        let historical = reopened
            .get_node_at(&node.core.scope, &node.core.id, resolved_c1)
            .await
            .unwrap();
        assert_eq!(historical.version, node.version);
        assert_eq!(historical.enrichment.unwrap().summary, "S1");
        assert_eq!(summary_lock_identity(&reopened, &node).await, before);
    }

    #[tokio::test]
    async fn summary_lock_2_dependency_resummary_preserves_predecessor_until_publication() {
        let (dir, storage, node) = summary_lock_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        summary_lock_submit(&storage, &node, "S1").await.unwrap();
        let original = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        let before = summary_lock_identity(&storage, &node).await;
        let original_vectors = summary_rows(&storage, &node).await;
        let dependency = eligible_node("dependency", c1);
        let mut changed_dependency = dependency.clone();
        changed_dependency.core.content = Some("dependency body changed at C2".into());
        changed_dependency.version = SnapshotWindow::open(c2);
        let mut request = candidate_request(
            Some(c1),
            c2,
            vec![changed_dependency.clone()],
            vec![],
            digest('c'),
            digest('d'),
        );
        let mut calls = contains_edge(&node, &changed_dependency, c2);
        calls.edge_family = EdgeFamily::DependsOn;
        calls.relation_kind = Some("calls".into());
        request.changes.edges.push(calls);
        request
            .retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(&storage, &node).await.expected_uuid,
                expected_version_start: c1,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        summary_lock_publish(&storage, request).await;
        let awaiting = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(awaiting.core, original.core);
        assert_eq!(summary_lock_identity(&storage, &node).await, before);
        assert_eq!(
            awaiting.enrichment, original.enrichment,
            "S1 must stay open while its dependency re-summary is owed"
        );
        assert_eq!(
            summary_rows(&storage, &node).await,
            original_vectors,
            "S1's vector must also stay open before publication"
        );
        summary_lock_submit_vector(&storage, &awaiting, "S2", vec![0.2, 0.6, 0.9])
            .await
            .unwrap();
        let publication = storage
            .get_artifact(&artifact())
            .await
            .unwrap()
            .latest_version;
        let successor = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        let identities = summary_lock_identity(&storage, &node).await;
        assert_eq!(identities.len(), 2);
        assert_ne!(identities[0].0, identities[1].0);
        assert!(
            publication > c2,
            "replacement publication must follow dependency invalidation"
        );
        assert_eq!(
            successor.version.version_start, publication,
            "replacement opens at the observed published head"
        );
        assert_eq!(identities[0].0, before[0].0);
        assert_eq!(identities[0].1, c1.value());
        assert_eq!(identities[1].1, publication.value());
        assert_eq!(
            identities[0].2,
            Some(successor.version.version_start.value())
        );
        assert_eq!(identities[1].2, None);
        assert_eq!(successor.core, original.core);
        assert_eq!(successor.enrichment.as_ref().unwrap().summary, "S2");
        let predecessor = storage
            .get_node_at(&node.core.scope, &node.core.id, c1)
            .await
            .unwrap();
        assert_eq!(predecessor.enrichment, original.enrichment);
        assert_eq!(predecessor.version.version_start, c1);
        assert_eq!(predecessor.version.version_end, Some(publication));
        let vectors = summary_rows(&storage, &node).await;
        assert_eq!(vectors.len(), 2, "one summary vector per version");
        assert_eq!(
            vectors[0],
            (
                original_vectors[0].0.clone(),
                c1.value(),
                Some(publication.value()),
                original_vectors[0].3.clone()
            )
        );
        assert_ne!(vectors[0].0, vectors[1].0);
        assert_eq!((vectors[1].1, vectors[1].2), (publication.value(), None));
        assert_ne!(vectors[0].3, vectors[1].3, "S2 owns its new vector bytes");
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(summary_lock_identity(&reopened, &node).await, identities);
        assert_eq!(summary_rows(&reopened, &node).await, vectors);
        assert_eq!(
            reopened
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            publication
        );
        for route in [
            RetainedHistoryRoute::Single,
            RetainedHistoryRoute::Page,
            RetainedHistoryRoute::Stream,
            RetainedHistoryRoute::BulkIds,
        ] {
            for (at, expected, start) in [
                (c1, "S1", c1),
                (c2, "S1", c1),
                (publication, "S2", publication),
            ] {
                let rows = retained_history_rows(&reopened, &node, at, route)
                    .await
                    .unwrap();
                let selected = rows
                    .iter()
                    .filter(|row| row.core.id == node.core.id)
                    .collect::<Vec<_>>();
                assert_eq!(selected.len(), 1, "{route:?} at {at:?}");
                assert_eq!(
                    selected[0].version.version_start, start,
                    "{route:?} at {at:?}"
                );
                assert_eq!(
                    selected[0].enrichment.as_ref().unwrap().summary,
                    expected,
                    "{route:?} at {at:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn summary_lock_3_competing_first_summary_stale_loser_has_zero_effects() {
        let (dir, storage, node) = summary_lock_store().await;
        let other = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        other
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        other.ensure_schema().await.unwrap();
        let stale = other
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        summary_lock_submit(&storage, &node, "winner S1")
            .await
            .unwrap();
        let before = retained_guard_capture(&storage).await;
        let identities = summary_lock_identity(&storage, &node).await;
        let error = summary_lock_submit(&other, &stale, "loser S2")
            .await
            .unwrap_err();
        assert!(
            matches!(error, SqliteError::CasDrift { id, cause: hylla_storage::CasDriftCause::AnchorDrift, .. } if id == node.core.id)
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        assert_eq!(summary_lock_identity(&storage, &node).await, identities);
        assert_eq!(identities.len(), 1);
        assert_eq!(
            storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .unwrap()
                .enrichment
                .unwrap()
                .summary,
            "winner S1"
        );
    }

    #[tokio::test]
    async fn summary_lock_4_selected_version_owns_late_summary_on_all_read_routes() {
        use futures::TryStreamExt;
        use hylla_model::SnapshotPredicate;

        let (dir, storage, node) = summary_lock_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let mut replacement = node.clone();
        replacement.core.content = Some("own content changed at C2".into());
        replacement.version = SnapshotWindow::open(c2);
        summary_lock_publish(
            &storage,
            candidate_request(
                Some(c1),
                c2,
                vec![replacement.clone()],
                vec![],
                digest('c'),
                digest('d'),
            ),
        )
        .await;
        summary_lock_publish(
            &storage,
            candidate_request(
                Some(c2),
                c3,
                vec![eligible_node("unrelated", c3)],
                vec![],
                digest('e'),
                digest('f'),
            ),
        )
        .await;
        summary_lock_submit(&storage, &replacement, "S2 written after C3")
            .await
            .unwrap();
        drop(storage);
        let storage = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        for route in [
            RetainedHistoryRoute::Single,
            RetainedHistoryRoute::Page,
            RetainedHistoryRoute::Stream,
            RetainedHistoryRoute::BulkIds,
        ] {
            for (at, expected) in [
                (c1, None),
                (c2, Some("S2 written after C3")),
                (c3, Some("S2 written after C3")),
            ] {
                let rows = retained_history_rows(&storage, &node, at, route)
                    .await
                    .unwrap();
                let selected = rows
                    .iter()
                    .filter(|row| row.core.id == node.core.id)
                    .collect::<Vec<_>>();
                assert_eq!(selected.len(), 1, "{route:?} at {at:?}");
                assert_eq!(
                    selected[0]
                        .enrichment
                        .as_ref()
                        .map(|value| value.summary.as_str()),
                    expected,
                    "{route:?} at {at:?}"
                );
            }
        }
        for (predicate, starts) in [
            (SnapshotPredicate::Before(c2), vec![c1]),
            (SnapshotPredicate::AtOrBefore(c2), vec![c1, c2]),
            (SnapshotPredicate::After(c1), vec![c2]),
            (SnapshotPredicate::AtOrAfter(c2), vec![c2]),
            (SnapshotPredicate::After(c2), vec![]),
        ] {
            let query = hylla_model::NodeQuery {
                scope: Some(node.core.scope.clone()),
                snapshot: Some(predicate),
                ..Default::default()
            };
            let streamed: Vec<Node> = storage.nodes(query.clone()).try_collect().await.unwrap();
            let paged = storage
                .nodes_page(query, NonZeroU32::new(1).unwrap(), None)
                .await
                .unwrap();
            let mut page_rows = paged.items;
            let mut cursor = paged.next_cursor;
            while let Some(next) = cursor {
                let page = storage
                    .nodes_page(
                        hylla_model::NodeQuery {
                            scope: Some(node.core.scope.clone()),
                            snapshot: Some(predicate),
                            ..Default::default()
                        },
                        NonZeroU32::new(1).unwrap(),
                        Some(next),
                    )
                    .await
                    .unwrap();
                page_rows.extend(page.items);
                cursor = page.next_cursor;
            }
            for rows in [streamed, page_rows] {
                let selected = rows
                    .iter()
                    .filter(|row| row.core.id == node.core.id)
                    .collect::<Vec<_>>();
                let mut actual = selected
                    .iter()
                    .map(|row| row.version.version_start)
                    .collect::<Vec<_>>();
                actual.sort();
                assert_eq!(actual, starts, "membership for {predicate:?}");
                for row in selected {
                    let expected = if row.version.version_start == c1 {
                        None
                    } else {
                        Some("S2 written after C3")
                    };
                    assert_eq!(
                        row.enrichment.as_ref().map(|value| value.summary.as_str()),
                        expected,
                        "selected version for {predicate:?}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn summary_lock_5_fresh_anchor_cannot_overwrite_original_uuid() {
        let (dir, storage, node) = summary_lock_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        summary_lock_submit(&storage, &node, "S1").await.unwrap();
        summary_lock_publish(
            &storage,
            candidate_request(
                Some(c1),
                c2,
                vec![eligible_node("unrelated", c2)],
                vec![],
                digest('c'),
                digest('d'),
            ),
        )
        .await;
        let fresh = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(fresh.enrichment.as_ref().unwrap().summary, "S1");
        let before = retained_guard_capture(&storage).await;
        let original_ids = summary_lock_identity(&storage, &node).await;
        let original_vectors = summary_rows(&storage, &node).await;
        match summary_lock_submit_vector(&storage, &fresh, "S2", vec![0.2, 0.6, 0.9]).await {
            Err(error) => {
                assert!(
                    matches!(error, SqliteError::CasDrift { id, cause: hylla_storage::CasDriftCause::MalformedIntent, .. } if id == node.core.id),
                    "a first-summary-only door must refuse with a typed intent error"
                );
                assert_eq!(retained_guard_capture(&storage).await, before);
            }
            Ok(_) => {
                let ids = summary_lock_identity(&storage, &node).await;
                assert_eq!(
                    ids.len(),
                    2,
                    "fresh S1 anchor must not permit S2 to overwrite the original UUID"
                );
                let publication = storage
                    .get_artifact(&artifact())
                    .await
                    .unwrap()
                    .latest_version;
                assert!(publication > c2);
                assert_eq!(
                    ids[0],
                    (
                        original_ids[0].0.clone(),
                        c1.value(),
                        Some(publication.value())
                    )
                );
                assert_ne!(ids[0].0, ids[1].0);
                assert_eq!((ids[1].1, ids[1].2), (publication.value(), None));
                let vectors = summary_rows(&storage, &node).await;
                assert_eq!(vectors.len(), 2);
                assert_eq!(
                    vectors[0],
                    (
                        original_vectors[0].0.clone(),
                        original_vectors[0].1,
                        Some(publication.value()),
                        original_vectors[0].3.clone()
                    )
                );
                assert_ne!(vectors[0].0, vectors[1].0);
                assert_eq!((vectors[1].1, vectors[1].2), (publication.value(), None));
                assert_ne!(vectors[0].3, vectors[1].3);
            }
        }
        let ids = summary_lock_identity(&storage, &node).await;
        let vectors = summary_rows(&storage, &node).await;
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(summary_lock_identity(&reopened, &node).await, ids);
        assert_eq!(summary_rows(&reopened, &node).await, vectors);
        assert_eq!(
            reopened
                .get_node_at(&node.core.scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment
                .unwrap()
                .summary,
            "S1"
        );
    }

    #[tokio::test]
    async fn summary_lock_6_fresh_resummary_preserves_s1_on_all_read_routes() {
        let (dir, storage, node) = summary_lock_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        summary_lock_submit(&storage, &node, "S1").await.unwrap();
        summary_lock_publish(
            &storage,
            candidate_request(
                Some(c1),
                c2,
                vec![eligible_node("unrelated", c2)],
                vec![],
                digest('c'),
                digest('d'),
            ),
        )
        .await;
        let fresh = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(fresh.enrichment.as_ref().unwrap().summary, "S1");
        let before = retained_guard_capture(&storage).await;
        let accepted = match summary_lock_submit(&storage, &fresh, "S2").await {
            Ok(_) => true,
            Err(error) => {
                assert!(
                    matches!(error, SqliteError::CasDrift { id, cause: hylla_storage::CasDriftCause::MalformedIntent, .. } if id == node.core.id)
                );
                assert_eq!(retained_guard_capture(&storage).await, before);
                false
            }
        };
        let publication = storage
            .get_artifact(&artifact())
            .await
            .unwrap()
            .latest_version;
        drop(storage);
        let reopened = SqliteStorage::open_local(dir.path().join("summary-locks.db"))
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        for route in [
            RetainedHistoryRoute::Single,
            RetainedHistoryRoute::Page,
            RetainedHistoryRoute::Stream,
            RetainedHistoryRoute::BulkIds,
        ] {
            for (at, expected) in [
                (c1, "S1"),
                (c2, "S1"),
                (publication, if accepted { "S2" } else { "S1" }),
            ] {
                let rows = retained_history_rows(&reopened, &node, at, route)
                    .await
                    .unwrap();
                let selected = rows
                    .iter()
                    .filter(|row| row.core.id == node.core.id)
                    .collect::<Vec<_>>();
                assert_eq!(selected.len(), 1, "{route:?} at {at:?}");
                assert_eq!(
                    selected[0].enrichment.as_ref().unwrap().summary,
                    expected,
                    "fresh re-summary must not rewrite selected history: {route:?} at {at:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn retained_summary_duplicate_target_rejects_atomically() {
        let (_dir, storage, node) = retained_guard_store().await;
        let mut request = retained_guard_request(&storage, &node).await;
        request
            .retained_summary_invalidations
            .push(request.retained_summary_invalidations[0].clone());
        let before = retained_guard_capture(&storage).await;
        assert_invalid_retained_target(
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap_err(),
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        request.retained_summary_invalidations.pop();
        assert_retained_guard_control(&storage, &node, request).await;
    }

    #[tokio::test]
    async fn retained_summary_anchor_after_base_rejects_before_row_lookup() {
        let (_dir, storage, node) = retained_guard_store().await;
        let mut request = retained_guard_request(&storage, &node).await;
        request.retained_summary_invalidations[0].expected_version_start =
            Snapshot::committed(2).unwrap();
        let before = retained_guard_capture(&storage).await;
        assert_invalid_retained_target(
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap_err(),
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        request.retained_summary_invalidations[0].expected_version_start =
            node.version.version_start;
        assert_retained_guard_control(&storage, &node, request).await;
    }

    #[tokio::test]
    async fn retained_summary_replacement_overlap_rejects_atomically() {
        let (_dir, storage, node) = retained_guard_store().await;
        let mut request = retained_guard_request(&storage, &node).await;
        let mut replacement = node.clone();
        replacement.version = SnapshotWindow::open(request.candidate);
        replacement.core.content = Some("changed own content".into());
        replacement.enrichment = None;
        request.changes.nodes.push(replacement.clone());
        let before = retained_guard_capture(&storage).await;
        assert_invalid_retained_target(
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap_err(),
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        request.retained_summary_invalidations.clear();
        assert!(
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap()
                .newly_applied
        );
        assert_eq!(
            node_windows(&storage, "nodes", node.core.id.as_str()).await,
            vec![
                (
                    node.version.version_start.value(),
                    Some(request.candidate.value())
                ),
                (request.candidate.value(), None)
            ]
        );
        let published_base = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(published_base.core.content, node.core.content);
        assert_eq!(
            published_base.version.version_start,
            node.version.version_start
        );
        storage
            .finalize_ingest_candidate(finalize_request(
                request.candidate,
                request.request_digest.clone(),
                vec![3],
            ))
            .await
            .unwrap();
        let published_successor = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(published_successor.core.content, replacement.core.content);
        assert_eq!(published_successor.version.version_start, request.candidate);
    }

    #[tokio::test]
    async fn summary_publication_before_content_anchor_rejects_atomically() {
        let (_dir, storage, _) = retained_guard_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let pending = eligible_node("later", c2);
        storage
            .apply(hylla_test_support::fixtures::make_changeset(
                pending.core.scope.clone(),
                vec![pending.clone()],
            ))
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c1
        );
        assert_eq!(
            storage
                .get_node(&pending.core.scope, &pending.core.id)
                .await
                .unwrap()
                .version
                .version_start,
            c2
        );
        assert!(summary_rows(&storage, &pending).await.is_empty());
        let before = retained_guard_capture(&storage).await;
        let error = submit_retained_summary(&storage, &pending)
            .await
            .unwrap_err();
        assert!(
            matches!(error, SqliteError::CasDrift { id, cause: hylla_storage::CasDriftCause::MalformedIntent, detail }
            if id == pending.core.id && detail == "summary publication must be committed and not precede its content anchor")
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        storage
            .advance_artifact_latest_version(&artifact(), c2)
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c2
        );
        submit_retained_summary(&storage, &pending).await.unwrap();
        let rows = summary_rows(&storage, &pending).await;
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].1, rows[0].2), (c2.value(), None));
        assert_eq!(
            storage
                .get_node(&pending.core.scope, &pending.core.id)
                .await
                .unwrap()
                .version
                .version_start,
            c2
        );
    }

    #[tokio::test]
    async fn rejected_embedding_at_existing_publication_removes_only_current_window() {
        let (_dir, storage, node) = retained_guard_store().await;
        let scope = node.core.scope.clone();
        let summary_before = summary_rows(&storage, &node).await;
        let nodes_before = node_windows(&storage, "nodes", node.core.id.as_str()).await;
        let content_before = node_windows(&storage, "node_embeddings", node.core.id.as_str()).await;
        assert_eq!(content_before.len(), 2);
        let before = retained_guard_capture(&storage).await;
        let content_identity: (String, i64, Option<i64>) = storage.conn.with_conn({
            let id = node.core.id.to_string();
            move |conn| Ok(conn.query_row(
                "SELECT uuid, version_start, version_end FROM node_embeddings WHERE node_id=?1 AND facet='content'",
                [id.as_str()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?)
        }).await.unwrap();
        assert!(!content_identity.0.is_empty());
        assert_eq!(
            (content_identity.1, content_identity.2),
            (node.version.version_start.value(), None)
        );
        let accepted = embedding_write(&node, vec![0.9, 0.1, 0.2]);
        assert_eq!(
            hylla_storage::VectorIndex::apply_embedding_outcomes(
                &storage,
                &scope,
                vec![accepted.clone()]
            )
            .await
            .unwrap()
            .embedded,
            1
        );
        let control = retained_guard_capture(&storage).await;
        assert_ne!(control, before);
        let mut rejected = accepted;
        rejected.outcome = EmbeddingOutcome::RejectedOverCap;
        assert_eq!(
            hylla_storage::VectorIndex::apply_embedding_outcomes(&storage, &scope, vec![rejected])
                .await
                .unwrap()
                .rejected_over_cap,
            1
        );
        assert_eq!(summary_rows(&storage, &node).await, summary_before);
        assert_eq!(
            node_windows(&storage, "nodes", node.core.id.as_str()).await,
            nodes_before
        );
        let mut rows = storage.conn.query(
            "SELECT uuid, version_start, version_end FROM node_embeddings WHERE node_id=?1 AND facet='content'",
            [node.core.id.as_str()],
        ).await.unwrap();
        assert!(rows.next().await.unwrap().is_none());
        let mut flags = storage
            .conn
            .query(
                "SELECT embedding_rejected FROM nodes WHERE node_id=?1 AND version_end IS NULL",
                [node.core.id.as_str()],
            )
            .await
            .unwrap();
        assert_eq!(
            flags.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn summary_publication_working_head_rejects_atomically() {
        let (_dir, storage, _) = retained_guard_store().await;
        let c1 = Snapshot::committed(1).unwrap();
        let pending = eligible_node("pending", c1);
        storage
            .apply(hylla_test_support::fixtures::make_changeset(
                pending.core.scope.clone(),
                vec![pending.clone()],
            ))
            .await
            .unwrap();
        let mut meta = storage.get_artifact(&artifact()).await.unwrap();
        meta.latest_version = Snapshot::working(1, 1).unwrap();
        storage.upsert_artifact(&artifact(), &meta).await.unwrap();
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            meta.latest_version
        );
        let before = retained_guard_capture(&storage).await;
        let error = submit_retained_summary(&storage, &pending)
            .await
            .unwrap_err();
        assert!(
            matches!(error, SqliteError::CasDrift { id, cause: hylla_storage::CasDriftCause::MalformedIntent, detail }
            if id == pending.core.id && detail == "summary publication must be committed and not precede its content anchor")
        );
        assert_eq!(retained_guard_capture(&storage).await, before);
        meta.latest_version = c1;
        storage.upsert_artifact(&artifact(), &meta).await.unwrap();
        submit_retained_summary(&storage, &pending).await.unwrap();
        let rows = summary_rows(&storage, &pending).await;
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].1, rows[0].2), (c1.value(), None));
    }

    #[tokio::test]
    async fn retained_summary_history_restart_replay_and_abandon_are_atomic() {
        retained_summary_lifecycle(false).await;
    }

    #[tokio::test]
    async fn finalized_retained_summary_can_be_reenriched_atomically() {
        retained_summary_lifecycle(true).await;
    }

    async fn retained_summary_lifecycle(resubmit: bool) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("retained.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let scope = Scope::Artifact(artifact());
        let mut node = eligible_node("caller", c1);
        node.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 3,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "historical dependency context".into(),
        });
        let mut summary_vector = embedding_write(&node, vec![0.4, 0.3, 0.2]);
        summary_vector.facet = EmbeddingFacet::Summary;
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![embedding_write(&node, vec![0.2, 0.3, 0.4]), summary_vector],
                digest('a'),
                digest('b'),
            ))
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let initial_latest: i64 = storage
            .conn
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT latest_version FROM artifacts WHERE artifact_id=?1 AND branch=?2",
                    (artifact().artifact_id.as_str(), artifact().branch.as_str()),
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(initial_latest, 1_000_000);
        let before = storage.node_windows(&scope, &node.core.id).await.unwrap();
        let identities_before = summary_lock_identity(&storage, &node).await;
        let vectors_before = summary_rows(&storage, &node).await;
        let state_before = retained_guard_capture(&storage).await;
        let mut request = at_epoch(
            candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d')),
            2,
        );
        request
            .retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(&storage, &node).await.expected_uuid,
                expected_version_start: c1,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        storage.conn.execute_batch("CREATE TRIGGER reject_retained_checkpoint BEFORE INSERT ON ingest_checkpoints BEGIN SELECT RAISE(ABORT, 'retained rollback probe'); END;").await.unwrap();
        let rollback_error = storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap_err();
        assert!(
            rollback_error
                .to_string()
                .contains("retained rollback probe"),
            "{rollback_error}"
        );
        assert_eq!(
            storage
                .get_node(&scope, &node.core.id)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(retained_guard_capture(&storage).await, state_before);
        storage
            .conn
            .execute_batch("DROP TRIGGER reject_retained_checkpoint")
            .await
            .unwrap();
        storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_node(&scope, &node.core.id)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(summary_rows(&storage, &node).await, vectors_before);
        assert_eq!(
            storage
                .get_node_at(&scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(
            storage
                .get_node_at(&scope, &node.core.id, c2)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(
            storage.node_windows(&scope, &node.core.id).await.unwrap(),
            before
        );
        assert_eq!(
            summary_lock_identity(&storage, &node).await,
            identities_before
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", node.core.id.as_str()).await,
            vec![(c1.value(), None), (c1.value(), None)]
        );
        let historical_page = storage
            .nodes_page(
                hylla_model::NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(hylla_model::SnapshotPredicate::At(c1)),
                    ..Default::default()
                },
                NonZeroU32::new(10).unwrap(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(historical_page.items[0].enrichment, node.enrichment);
        use futures::TryStreamExt;
        let historical_stream: Vec<_> = storage
            .nodes(hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(hylla_model::SnapshotPredicate::At(c1)),
                ..Default::default()
            })
            .try_collect()
            .await
            .unwrap();
        assert_eq!(historical_stream[0].enrichment, node.enrichment);
        let historical_ids: Vec<_> = storage
            .nodes_by_ids_at(&scope, std::slice::from_ref(&node.core.id), c1)
            .try_collect()
            .await
            .unwrap();
        assert_eq!(historical_ids[0].enrichment, node.enrichment);
        drop(storage);
        let recovered = SqliteStorage::open_local(&path).await.unwrap();
        recovered
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        recovered.ensure_schema().await.unwrap();
        let applied_state = retained_guard_capture(&recovered).await;
        assert!(
            !recovered
                .apply_ingest_candidate(request)
                .await
                .unwrap()
                .newly_applied
        );
        assert_eq!(retained_guard_capture(&recovered).await, applied_state);
        recovered
            .abandon_ingest_candidate(&artifact(), c2)
            .await
            .unwrap();
        assert_eq!(
            recovered
                .get_node(&scope, &node.core.id)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(summary_rows(&recovered, &node).await, vectors_before);
        assert_eq!(
            summary_lock_identity(&recovered, &node).await,
            identities_before
        );
        assert!(
            !recovered
                .summary_replacement_due(&scope, &node.core.id, c1, c2)
                .await
                .unwrap()
        );
        let mut published = at_epoch(
            candidate_request(Some(c1), c2, vec![], vec![], digest('e'), digest('f')),
            4,
        );
        published
            .retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(&recovered, &node).await.expected_uuid,
                expected_version_start: c1,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        recovered.apply_ingest_candidate(published).await.unwrap();
        recovered
            .finalize_ingest_candidate(finalize_request(c2, digest('e'), vec![2]))
            .await
            .unwrap();
        assert_eq!(
            recovered
                .get_node_at(&scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(
            recovered
                .get_node_at(&scope, &node.core.id, c2)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert!(
            recovered
                .summary_replacement_due(&scope, &node.core.id, c1, c2)
                .await
                .unwrap()
        );
        assert_eq!(summary_rows(&recovered, &node).await, vectors_before);
        if !resubmit {
            return;
        }
        let pending = recovered.get_node(&scope, &node.core.id).await.unwrap();
        assert_eq!(pending.core, node.core);
        assert_eq!(pending.version, node.version);
        let vectors_before = summary_rows(&recovered, &node).await;
        assert_eq!(vectors_before.len(), 1);
        assert_eq!(vectors_before[0].1, c1.value());
        assert_eq!(vectors_before[0].2, None);
        assert_eq!(
            vectors_before[0].3,
            [0.4_f32, 0.3, 0.2]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        submit_retained_summary(&recovered, &pending).await.expect(
            "valid retained-caller replacement must publish its summary and vector atomically",
        );
        let completed = recovered.get_node(&scope, &node.core.id).await.unwrap();
        let publication = recovered
            .get_artifact(&artifact())
            .await
            .unwrap()
            .latest_version;
        assert!(publication > c2);
        assert_eq!(
            recovered
                .summary_snapshot_sources(&artifact())
                .await
                .unwrap(),
            vec![hylla_storage::SummarySnapshotSource {
                snapshot: publication,
                source_snapshot: c2
            }]
        );
        assert_eq!(completed.core, node.core);
        assert_eq!(completed.version, SnapshotWindow::open(publication));
        assert_eq!(completed.enrichment.as_ref().unwrap().review_pass, 4);
        let identities = summary_lock_identity(&recovered, &node).await;
        assert_eq!(identities.len(), 2);
        assert_eq!(
            identities[0],
            (
                identities_before[0].0.clone(),
                c1.value(),
                Some(publication.value())
            )
        );
        assert_eq!(
            (identities[1].1, identities[1].2),
            (publication.value(), None)
        );
        assert_ne!(identities[0].0, identities[1].0);
        assert_eq!(
            completed.enrichment.as_ref().unwrap().summary,
            "fresh dependency context"
        );
        let vectors_after = summary_rows(&recovered, &node).await;
        assert_eq!(vectors_after.len(), 2);
        assert_eq!(
            vectors_after[0],
            (
                vectors_before[0].0.clone(),
                c1.value(),
                Some(publication.value()),
                vectors_before[0].3.clone()
            )
        );
        assert_eq!(vectors_after[1].1, publication.value());
        let latest_version: i64 = recovered
            .conn
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT latest_version FROM artifacts WHERE artifact_id=?1 AND branch=?2",
                    (artifact().artifact_id.as_str(), artifact().branch.as_str()),
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(latest_version, publication.value());
        assert!(vectors_after[1].2.is_none());
        assert_ne!(vectors_after[0].0, vectors_after[1].0);
        assert_eq!(
            vectors_after[1].3,
            [0.8_f32, 0.1, 0.2]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        for route in [
            RetainedHistoryRoute::Single,
            RetainedHistoryRoute::Page,
            RetainedHistoryRoute::Stream,
            RetainedHistoryRoute::BulkIds,
        ] {
            for (at, enrichment) in [
                (c1, node.enrichment.clone()),
                (c2, node.enrichment.clone()),
                (publication, completed.enrichment.clone()),
            ] {
                let rows = retained_history_rows(&recovered, &node, at, route)
                    .await
                    .unwrap();
                assert_eq!(rows.len(), 1, "{route:?} at {at:?}");
                assert_eq!(rows[0].enrichment, enrichment);
            }
        }
        let state = retained_guard_capture(&recovered).await;
        assert!(submit_retained_summary(&recovered, &pending).await.is_err());
        assert_eq!(retained_guard_capture(&recovered).await, state);
    }

    #[tokio::test]
    async fn later_completion_preserves_retained_summary_pending_interval() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending-interval.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let scope = Scope::Artifact(artifact());
        let mut node = eligible_node("vectorless-caller", c1);
        node.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 3,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "prior dependency context".into(),
        });
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![],
                digest('a'),
                digest('b'),
            ))
            .await
            .expect("supported vectorless candidate");
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        assert!(summary_rows(&storage, &node).await.is_empty());
        let original_windows = storage.node_windows(&scope, &node.core.id).await.unwrap();
        let mut invalidation = at_epoch(
            candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d')),
            2,
        );
        invalidation.retained_summary_invalidations.push(
            hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: candidate_generation(&storage, &node).await.expected_uuid,
                expected_version_start: c1,
                expected_content_fingerprint: node.core.content_fingerprint(),
            },
        );
        storage.apply_ingest_candidate(invalidation).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        let pending = storage.get_node(&scope, &node.core.id).await.unwrap();
        assert_eq!(pending.core, node.core);
        assert_eq!(pending.version, node.version);
        assert_eq!(pending.enrichment, node.enrichment);
        assert!(
            storage
                .summary_replacement_due(&scope, &node.core.id, c1, c2)
                .await
                .unwrap()
        );
        assert_eq!(
            storage
                .get_node_at(&scope, &node.core.id, c2)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(
            storage
                .get_node_at(&scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );

        let original_ids = summary_lock_identity(&storage, &node).await;
        let later = eligible_node("later-publication", c3);
        storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(Some(c2), c3, vec![later], vec![], digest('e'), digest('f')),
                4,
            ))
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c3, digest('e'), vec![3]))
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c3
        );
        submit_retained_summary(&storage, &pending)
            .await
            .expect("first summary vector has no closed primary key to collide with");
        let completed = storage.get_node(&scope, &node.core.id).await.unwrap();
        assert_eq!(completed.core, node.core);
        let publication = storage
            .get_artifact(&artifact())
            .await
            .unwrap()
            .latest_version;
        assert!(publication > c3);
        assert_eq!(
            storage.summary_snapshot_sources(&artifact()).await.unwrap(),
            vec![hylla_storage::SummarySnapshotSource {
                snapshot: publication,
                source_snapshot: c3
            }]
        );
        assert_eq!(completed.version, SnapshotWindow::open(publication));
        assert_eq!(completed.enrichment.as_ref().unwrap().review_pass, 4);
        assert_eq!(
            completed.enrichment.as_ref().unwrap().summary,
            "fresh dependency context"
        );
        let vectors = summary_rows(&storage, &node).await;
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].1, publication.value());
        assert!(vectors[0].2.is_none());
        assert_eq!(
            vectors[0].3,
            [0.8_f32, 0.1, 0.2]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert_eq!(original_windows.len(), 1);
        let identities = summary_lock_identity(&storage, &node).await;
        assert_eq!(identities.len(), 2);
        assert_eq!(
            identities[0],
            (
                original_ids[0].0.clone(),
                c1.value(),
                Some(publication.value())
            )
        );
        assert_eq!(
            (identities[1].1, identities[1].2),
            (publication.value(), None)
        );
        assert_ne!(identities[0].0, identities[1].0);
        drop(storage);

        let recovered = SqliteStorage::open_local(&path).await.unwrap();
        recovered.ensure_schema().await.unwrap();
        assert_eq!(
            recovered
                .get_node_at(&scope, &node.core.id, c1)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        assert_eq!(summary_lock_identity(&recovered, &node).await, identities);
        assert_eq!(summary_rows(&recovered, &node).await, vectors);
        for route in [
            RetainedHistoryRoute::Single,
            RetainedHistoryRoute::Page,
            RetainedHistoryRoute::Stream,
            RetainedHistoryRoute::BulkIds,
        ] {
            for (at, expected, start) in [
                (c2, node.enrichment.clone(), c1),
                (c3, node.enrichment.clone(), c1),
                (publication, completed.enrichment.clone(), publication),
            ] {
                let rows = retained_history_rows(&recovered, &node, at, route)
                    .await
                    .unwrap();
                let selected = rows
                    .iter()
                    .filter(|row| row.core.id == node.core.id)
                    .collect::<Vec<_>>();
                assert_eq!(selected.len(), 1, "{route:?} at {at:?}");
                assert_eq!(selected[0].enrichment, expected);
                assert_eq!(selected[0].version.version_start, start);
            }
        }
    }

    #[tokio::test]
    async fn repeated_retained_summary_completion_keeps_each_pending_interval() {
        use futures::TryStreamExt;

        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let scope = Scope::Artifact(artifact());
        let mut node = eligible_node("repeated-caller", c1);
        node.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "original context".into(),
        });
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![],
                digest('a'),
                digest('b'),
            ))
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let mut expected_versions = vec![(c1, node.clone())];
        let mut expected_sources = Vec::new();
        for round in 0..2 {
            let base = storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version;
            let at = Snapshot::committed(base.value() / 1_000_000 + 1).unwrap();
            let epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
            let mut request = at_epoch(
                candidate_request(Some(base), at, vec![], vec![], digest('a'), digest('b')),
                epoch,
            );
            let prior = storage.get_node(&scope, &node.core.id).await.unwrap();
            let prior_vectors = summary_rows(&storage, &node).await;
            request.retained_summary_invalidations.push(
                hylla_storage::RetainedSummaryInvalidation {
                    node_id: node.core.id.clone(),
                    expected_uuid: candidate_generation(&storage, &prior).await.expected_uuid,
                    expected_version_start: prior.version.version_start,
                    expected_content_fingerprint: prior.core.content_fingerprint(),
                },
            );
            storage.apply_ingest_candidate(request).await.unwrap();
            storage
                .finalize_ingest_candidate(finalize_request(at, digest('a'), vec![round as u8]))
                .await
                .unwrap();
            let pending = storage.get_node(&scope, &node.core.id).await.unwrap();
            assert_eq!(pending, prior);
            assert_eq!(summary_rows(&storage, &node).await, prior_vectors);
            expected_versions.push((at, prior.clone()));
            {
                if round == 0 {
                    let before = retained_guard_capture(&storage).await;
                    storage.conn.execute_batch(
                        "CREATE TRIGGER reject_completion_vector BEFORE INSERT ON node_embeddings \
                         BEGIN SELECT RAISE(ABORT, 'completion rollback probe'); END;",
                    ).await.unwrap();
                    let error = submit_retained_summary(&storage, &pending)
                        .await
                        .unwrap_err();
                    assert!(
                        error.to_string().contains("completion rollback probe"),
                        "{error:?}"
                    );
                    assert_eq!(retained_guard_capture(&storage).await, before);
                    assert_eq!(
                        storage.get_node(&scope, &node.core.id).await.unwrap(),
                        pending
                    );
                    assert_eq!(summary_rows(&storage, &node).await, prior_vectors);
                    storage
                        .conn
                        .execute_batch("DROP TRIGGER reject_completion_vector")
                        .await
                        .unwrap();
                }
                submit_retained_summary(&storage, &pending).await.unwrap();
                let completed = storage.get_node(&scope, &node.core.id).await.unwrap();
                let publication = storage
                    .get_artifact(&artifact())
                    .await
                    .unwrap()
                    .latest_version;
                assert!(publication > at);
                expected_sources.push(hylla_storage::SummarySnapshotSource {
                    snapshot: publication,
                    source_snapshot: at,
                });
                assert_eq!(
                    storage.summary_snapshot_sources(&artifact()).await.unwrap(),
                    expected_sources
                );
                assert_eq!(completed.version, SnapshotWindow::open(publication));
                assert_eq!(
                    completed.enrichment.as_ref().unwrap().review_pass,
                    prior.enrichment.as_ref().unwrap().review_pass + 1
                );
                let vectors = summary_rows(&storage, &node).await;
                assert_eq!(vectors.len(), round + 1);
                assert_eq!(
                    (vectors[round].1, vectors[round].2),
                    (publication.value(), None)
                );
                if round > 0 {
                    assert_eq!(
                        vectors[0],
                        (
                            prior_vectors[0].0.clone(),
                            prior_vectors[0].1,
                            Some(publication.value()),
                            prior_vectors[0].3.clone()
                        )
                    );
                    assert_ne!(vectors[0].0, vectors[1].0);
                }
                expected_versions.push((publication, completed));
            }
        }
        let identities = summary_lock_identity(&storage, &node).await;
        assert_eq!(identities.len(), 3);
        for pair in identities.windows(2) {
            assert_eq!(pair[0].2, Some(pair[1].1));
            assert_ne!(pair[0].0, pair[1].0);
        }
        for (at, expected) in expected_versions {
            let query = hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(hylla_model::SnapshotPredicate::At(at)),
                ..Default::default()
            };
            let single = storage
                .get_node_at(&scope, &node.core.id, at)
                .await
                .unwrap();
            let page = storage
                .nodes_page(query.clone(), NonZeroU32::new(10).unwrap(), None)
                .await
                .unwrap();
            let stream: Vec<_> = storage.nodes(query).try_collect().await.unwrap();
            let ids: Vec<_> = storage
                .nodes_by_ids_at(&scope, std::slice::from_ref(&node.core.id), at)
                .try_collect()
                .await
                .unwrap();
            for actual in [&single, &page.items[0], &stream[0], &ids[0]] {
                assert_eq!(actual.enrichment, expected.enrichment);
                assert_eq!(actual.core, expected.core);
                assert_eq!(actual.version.version_start, expected.version.version_start);
                let identity = identities
                    .iter()
                    .find(|(_, start, _)| *start == expected.version.version_start.value())
                    .unwrap();
                assert_eq!(actual.version.version_end.map(Snapshot::value), identity.2);
            }
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum RetainedHistoryRoute {
        Single,
        Page,
        Stream,
        BulkIds,
    }

    async fn retained_history_rows(
        storage: &SqliteStorage,
        node: &Node,
        at: Snapshot,
        route: RetainedHistoryRoute,
    ) -> Result<Vec<Node>, SqliteError> {
        use futures::TryStreamExt;

        let scope = &node.core.scope;
        let query = hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(hylla_model::SnapshotPredicate::At(at)),
            ..Default::default()
        };
        match route {
            RetainedHistoryRoute::Single => storage
                .get_node_at(scope, &node.core.id, at)
                .await
                .map(|node| vec![node]),
            RetainedHistoryRoute::Page => storage
                .nodes_page(query, NonZeroU32::new(10).unwrap(), None)
                .await
                .map(|page| page.items),
            RetainedHistoryRoute::Stream => storage.nodes(query).try_collect().await,
            RetainedHistoryRoute::BulkIds => {
                storage
                    .nodes_by_ids_at(scope, std::slice::from_ref(&node.core.id), at)
                    .try_collect()
                    .await
            }
        }
    }

    async fn retained_history_upgrade_fixture(
        legacy: bool,
        complete: bool,
    ) -> (tempfile::TempDir, SqliteStorage, Node, Option<Node>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("retained-history-upgrade.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let mut original = eligible_node("legacy-retained-caller", c1);
        original.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "original dependency context".into(),
        });
        for band in 1..=3 {
            let at = Snapshot::committed(band).unwrap();
            let epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
            let mut request = at_epoch(
                candidate_request(
                    (band > 1).then(|| Snapshot::committed(band - 1).unwrap()),
                    at,
                    if band == 1 {
                        vec![original.clone()]
                    } else {
                        vec![]
                    },
                    vec![],
                    digest('a'),
                    digest('b'),
                ),
                epoch,
            );
            if band == 2 {
                request.retained_summary_invalidations.push(
                    hylla_storage::RetainedSummaryInvalidation {
                        node_id: original.core.id.clone(),
                        expected_uuid: candidate_generation(&storage, &original)
                            .await
                            .expected_uuid,
                        expected_version_start: c1,
                        expected_content_fingerprint: original.core.content_fingerprint(),
                    },
                );
            }
            storage.apply_ingest_candidate(request).await.unwrap();
            storage
                .finalize_ingest_candidate(finalize_request(at, digest('a'), vec![band as u8]))
                .await
                .unwrap();
        }
        let pending = storage
            .get_node(&original.core.scope, &original.core.id)
            .await
            .unwrap();
        assert!(pending.enrichment.is_some());
        assert!(
            storage
                .summary_replacement_due(
                    &original.core.scope,
                    &original.core.id,
                    c1,
                    Snapshot::committed(3).unwrap()
                )
                .await
                .unwrap()
        );
        assert!(
            !legacy,
            "this fixture exercises only fresh-corpus publication"
        );
        let completed = if complete {
            summary_lock_submit(&storage, &pending, "completed dependency context")
                .await
                .unwrap();
            Some(
                storage
                    .get_node(&original.core.scope, &original.core.id)
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        drop(storage);
        let recovered = SqliteStorage::open_local(&path).await.unwrap();
        recovered
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        recovered.ensure_schema().await.unwrap();
        let head = recovered
            .get_node(&original.core.scope, &original.core.id)
            .await
            .unwrap();
        assert_eq!(head.core, original.core);
        assert_eq!(
            head.version,
            completed.as_ref().unwrap_or(&original).version
        );
        assert_eq!(
            head.enrichment,
            completed.as_ref().unwrap_or(&original).enrichment
        );
        assert_eq!(
            recovered
                .get_node_at(&original.core.scope, &original.core.id, c1)
                .await
                .unwrap()
                .enrichment,
            original.enrichment
        );
        (dir, recovered, original, completed)
    }

    #[tokio::test]
    async fn metadata_delete_then_cas_submit_never_loses_completion_history() {
        assert_metadata_delete_submit_preserves_completion(false).await;
    }

    #[tokio::test]
    async fn metadata_delete_then_vector_submit_never_loses_completion_history() {
        assert_metadata_delete_submit_preserves_completion(true).await;
    }

    async fn assert_metadata_delete_submit_preserves_completion(with_vector: bool) {
        {
            let (dir, storage, original, _) = retained_history_upgrade_fixture(false, false).await;
            let scope = &original.core.scope;
            let pending = storage.get_node(scope, &original.core.id).await.unwrap();
            storage.delete_artifact(&artifact()).await.unwrap();
            assert!(matches!(
                storage.get_artifact(&artifact()).await,
                Err(SqliteError::ArtifactNotFound(ref target)) if target == &artifact()
            ));
            assert_eq!(
                storage.get_node(scope, &original.core.id).await.unwrap(),
                pending
            );
            let before = retained_guard_capture(&storage).await;
            let mut submitted = pending.clone();
            submitted.enrichment = Some(hylla_model::Enrichment {
                algo_provenance: "test".into(),
                algo_version: "1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: pending.enrichment.as_ref().unwrap().review_pass + 1,
                status: hylla_model::EnrichmentStatus::Enriched,
                summary: "fresh dependency context".into(),
            });
            let result = if with_vector {
                submit_retained_summary(&storage, &pending).await
            } else {
                storage
                    .apply_cas(
                        hylla_test_support::fixtures::make_changeset(
                            scope.clone(),
                            vec![submitted.clone()],
                        ),
                        hylla_storage::CasExpectation {
                            node_id: pending.core.id.clone(),
                            expected_version_start: pending.version.version_start,
                            intent: hylla_storage::CasIntent::EnrichmentSubmit {
                                expected_content_fingerprint: pending.core.content_fingerprint(),
                                expected_prior_enrichment: pending.enrichment.clone(),
                                children: Default::default(),
                            },
                        },
                    )
                    .await
            };
            assert!(
                result.is_err(),
                "a replacement cannot publish without artifact metadata"
            );
            assert_eq!(
                retained_guard_capture(&storage).await,
                before,
                "rejection must roll back summary, vector, timeline and epoch: {result:?}"
            );
            drop(storage);
            let recovered =
                SqliteStorage::open_local(dir.path().join("retained-history-upgrade.db"))
                    .await
                    .unwrap();
            recovered.ensure_schema().await.unwrap();
            assert_eq!(retained_guard_capture(&recovered).await, before);
            assert_eq!(
                recovered.get_node(scope, &original.core.id).await.unwrap(),
                pending
            );
        }
    }

    #[tokio::test]
    async fn ordinary_retirement_preserves_retained_summary_timeline_and_readable_history() {
        let (dir, storage, original, _) = retained_history_upgrade_fixture(false, false).await;
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let pending = storage
            .get_node(&original.core.scope, &original.core.id)
            .await
            .unwrap();
        submit_retained_summary(&storage, &pending).await.unwrap();
        let completed = storage
            .get_node(&original.core.scope, &original.core.id)
            .await
            .unwrap();
        let before = retained_guard_capture(&storage).await;
        let source = Snapshot::committed(3).unwrap();
        assert!(completed.version.version_start > source);
        assert_eq!(
            storage.summary_snapshot_sources(&artifact()).await.unwrap(),
            vec![hylla_storage::SummarySnapshotSource {
                snapshot: completed.version.version_start,
                source_snapshot: source,
            }]
        );
        let c4 =
            Snapshot::committed(completed.version.version_start.value() / 1_000_000 + 1).unwrap();
        let mut replacement = original.clone();
        replacement.version = SnapshotWindow::open(c4);
        replacement.core.content = Some("replacement content without a summary".into());
        replacement.enrichment = None;
        let epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(
                    Some(completed.version.version_start),
                    c4,
                    vec![replacement.clone()],
                    vec![],
                    digest('c'),
                    digest('d'),
                ),
                epoch,
            ))
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c4, digest('c'), vec![4]))
            .await
            .unwrap();
        assert_eq!(
            node_windows(&storage, "nodes", original.core.id.as_str()).await,
            vec![
                (
                    original.version.version_start.value(),
                    Some(completed.version.version_start.value())
                ),
                (completed.version.version_start.value(), Some(c4.value())),
                (c4.value(), None)
            ]
        );
        let vectors = summary_rows(&storage, &original).await;
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].2, Some(c4.value()));
        drop(storage);
        let recovered = SqliteStorage::open_local(dir.path().join("retained-history-upgrade.db"))
            .await
            .unwrap();
        recovered.ensure_schema().await.unwrap();
        let after = retained_guard_capture(&recovered).await;
        for table in [
            "retained_summary_invalidations",
            "summary_replacements_due",
            "summary_snapshot_sources",
        ] {
            assert_eq!(
                table_rows(&after, table),
                table_rows(&before, table),
                "{table}"
            );
        }
        for prior in table_rows(&before, "structural_publications") {
            assert!(table_rows(&after, "structural_publications").contains(prior));
        }
        assert_eq!(
            recovered
                .get_node(&original.core.scope, &original.core.id)
                .await
                .unwrap(),
            replacement
        );
        for band in 1..c4.band() {
            for route in [
                RetainedHistoryRoute::Single,
                RetainedHistoryRoute::Page,
                RetainedHistoryRoute::Stream,
                RetainedHistoryRoute::BulkIds,
            ] {
                let rows = retained_history_rows(
                    &recovered,
                    &original,
                    Snapshot::committed(band).unwrap(),
                    route,
                )
                .await
                .unwrap();
                assert_eq!(rows.len(), 1, "{route:?} at C{band}");
                assert_eq!(rows[0].core, original.core);
                assert_eq!(
                    rows[0].version,
                    SnapshotWindow {
                        version_start: if band < completed.version.version_start.band() {
                            original.version.version_start
                        } else {
                            completed.version.version_start
                        },
                        version_end: Some(if band < completed.version.version_start.band() {
                            completed.version.version_start
                        } else {
                            c4
                        }),
                    }
                );
                assert_eq!(
                    rows[0].enrichment,
                    if band < completed.version.version_start.band() {
                        original.enrichment.clone()
                    } else {
                        completed.enrichment.clone()
                    },
                    "{route:?} at C{band}"
                );
            }
        }
    }

    #[tokio::test]
    async fn replacement_due_apply_replay_and_abandon_preserve_accepted_summary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("replacement.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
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
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![content_vector, summary_vector],
                digest('a'),
                digest('b'),
            ))
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let node_id = node.core.id.clone();
        let uuid: String = storage
            .conn
            .with_conn(move |conn| {
                Ok(conn.query_row(
                    "SELECT uuid FROM nodes WHERE node_id=?1 AND version_end IS NULL",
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
                    invalid.changes.nodes.push(rewritten);
                }
                _ => unreachable!(),
            }
            assert!(
                storage.apply_ingest_candidate(invalid).await.is_err(),
                "{fault}"
            );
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
        let storage = SqliteStorage::open_local(&path).await.unwrap();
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
        let request_digest = digest('a');
        let node = eligible_node("vectorless", candidate);
        let request = candidate_request(
            None,
            candidate,
            vec![node.clone()],
            Vec::new(),
            request_digest.clone(),
            digest('b'),
        );

        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("apply candidate");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(
            applied.checkpoint.embedding_report,
            EmbeddingApplyReport::default()
        );
        assert!(matches!(
            storage.get_artifact(&artifact()).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));
        assert!(matches!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await,
            Err(SqliteError::NodeNotFound { .. })
        ));

        // Same logical request replays the first winner even when the retry
        // offers a different write digest.
        let mut retry = request;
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
    }

    #[tokio::test]
    async fn publication_mapping_is_hydrated_and_exact_across_apply_and_finalize_replay() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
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
        request.publication_mapping = Some(mapping.clone());

        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("apply mapped candidate");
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
            .apply_ingest_candidate(request)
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
    }

    /// A candidate whose commit hash an earlier snapshot already holds rolls
    /// back whole: no node, no checkpoint change, no epoch advance. Left to
    /// finalize, the rows would land first and the checkpoint stick `Applied`.
    #[tokio::test]
    async fn candidate_reusing_a_published_commit_hash_writes_nothing() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        first.publication_mapping = Some(mapping(c1, "deadbeef"));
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
        second.publication_mapping = Some(mapping(c2, "deadbeef"));
        assert!(matches!(
            Storage::apply_ingest_candidate(&storage, second.clone()).await,
            Err(StorageError::DuplicateGitHash {
                ref git_hash,
                existing_snapshot,
                ..
            }) if git_hash == "deadbeef" && existing_snapshot == c1.value()
        ));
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
        second.publication_mapping = Some(mapping(c2, "cafef00d"));
        storage
            .apply_ingest_candidate(second)
            .await
            .expect("a new commit applies");
    }

    #[tokio::test]
    async fn differing_mapping_conflict_leaves_applied_checkpoint_epoch_and_head_unchanged() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        request.publication_mapping = Some(mapping.clone());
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
        assert!(matches!(
            Storage::finalize_ingest_candidate(&storage, finalize).await,
            Err(StorageError::SnapshotVersionConflict {
                snapshot,
                ..
            }) if snapshot == candidate.value()
        ));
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let base = Snapshot::committed(1).expect("base");
        let candidate = Snapshot::committed(2).expect("candidate");
        let drift = Snapshot::committed(3).expect("drift");
        storage
            .upsert_artifact(
                &artifact(),
                &ArtifactMeta {
                    display_name: "checkpoint".into(),
                    latest_version: base,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("seed base");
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
            1,
        );
        request.publication_mapping = Some(mapping.clone());
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("apply candidate");
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );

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
        assert!(matches!(
            Storage::finalize_ingest_candidate(&storage, finalize).await,
            Err(StorageError::IngestHeadDrift { .. })
        ));
        assert_eq!(row_count(&storage, "snapshot_versions").await, 0);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let first = Snapshot::committed(1).expect("c1");
        let second = Snapshot::committed(2).expect("c2");
        let first_digest = digest('5');
        let mapping = SnapshotVersion {
            snapshot: first,
            version: None,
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
        first_request.publication_mapping = Some(mapping.clone());
        storage
            .apply_ingest_candidate(first_request)
            .await
            .expect("apply first");

        assert!(matches!(
            Storage::apply_ingest_candidate(
                &storage,
                at_epoch(
                    candidate_request(
                        Some(first),
                        second,
                        vec![eligible_node("too-early", second)],
                        Vec::new(),
                        digest('7'),
                        digest('8'),
                    ),
                    1,
                ),
            )
            .await,
            Err(StorageError::IngestInProgress { .. })
        ));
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

        let next = storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(
                    Some(first),
                    second,
                    vec![eligible_node("second", second)],
                    Vec::new(),
                    digest('9'),
                    digest('a'),
                ),
                2,
            ))
            .await
            .expect("next candidate begins only after atomic publication");
        assert!(next.newly_applied);
    }

    #[tokio::test]
    async fn finalized_mapping_replay_fails_loud_when_mapping_is_missing_or_corrupt() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        request.publication_mapping = Some(mapping.clone());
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
        assert!(matches!(
            Storage::finalize_ingest_candidate(&storage, replay).await,
            Err(StorageError::SnapshotVersionConflict { .. })
        ));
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
        assert!(matches!(
            Storage::finalize_ingest_candidate(&storage, corrupt_replay).await,
            Err(StorageError::SnapshotVersionSchemeMissing { .. })
        ));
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(3).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
        let node = eligible_node("embedded", candidate);
        let request_digest = digest('d');
        let request = candidate_request(
            None,
            candidate,
            vec![node.clone()],
            vec![embedding_write(&node, vec![1.0, 0.0, 0.0])],
            request_digest.clone(),
            digest('e'),
        );

        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("apply");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.apply_report.nodes_written, 1);
        assert_eq!(applied.checkpoint.embedding_report.embedded, 1);
        assert_eq!(row_count(&storage, "nodes").await, 1);
        assert_eq!(row_count(&storage, "node_embeddings").await, 1);
        assert!(matches!(
            storage.get_artifact(&artifact()).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));

        // The checkpoint comparison precedes surfacing vector prevalidation:
        // same logical request replays even with invalid new provider output.
        let mut retry = request;
        retry.write_digest = digest('f');
        retry.embeddings[0].outcome = EmbeddingOutcome::Embedded(vec![1.0]);
        let replay = storage
            .apply_ingest_candidate(retry)
            .await
            .expect("first-winner replay");
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint.write_digest, digest('e'));
        assert_eq!(row_count(&storage, "node_embeddings").await, 1);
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let first_digest = digest('0');
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![eligible_node("first", c1)],
                Vec::new(),
                first_digest.clone(),
                digest('1'),
            ))
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first_digest, vec![1]))
            .await
            .expect("finalize c1");

        let second_digest = digest('2');
        assert!(matches!(
            Storage::apply_ingest_candidate(
                &storage,
                at_epoch(candidate_request(
                    None,
                    c2,
                    vec![eligible_node("wrong-base", c2)],
                    Vec::new(),
                    second_digest.clone(),
                    digest('3'),
                ), 2),
            )
            .await,
            Err(StorageError::IngestHeadDrift {
                expected: None,
                actual: Some(actual),
                ..
            }) if actual == c1.value()
        ));
        let retained = storage
            .ingest_checkpoint(&artifact())
            .await
            .expect("checkpoint")
            .expect("retained c1");
        assert_eq!(retained.candidate_snapshot, c1);
        assert_eq!(retained.state, IngestCheckpointState::Finalized);

        let applied = storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("second", c2)],
                    Vec::new(),
                    second_digest,
                    digest('4'),
                ),
                2,
            ))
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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

        let error = storage
            .apply_ingest_candidate(candidate_request(
                None,
                candidate,
                vec![first.clone(), second.clone()],
                vec![
                    embedding_write(&first, vec![1.0, 0.0]),
                    embedding_write(&second, vec![0.0, 1.0]),
                ],
                digest('1'),
                digest('2'),
            ))
            .await
            .expect_err("late vector failure");
        assert!(error.to_string().contains("late candidate vector failure"));
        assert_eq!(row_count(&storage, "nodes").await, 0);
        assert_eq!(row_count(&storage, "node_embeddings").await, 0);
        assert!(
            storage
                .ingest_checkpoint(&artifact())
                .await
                .expect("checkpoint read")
                .is_none()
        );
    }

    /// A re-ingest whose only change is a file that left the ingest writes no
    /// row, yet must still close that file's rows and vectors at its own
    /// candidate snapshot.
    #[tokio::test]
    async fn an_eviction_only_candidate_closes_the_file_at_its_candidate() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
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
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![prior.clone()],
                vec![embedding_write(&prior, vec![1.0, 0.0])],
                first.clone(),
                digest('b'),
            ))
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
        eviction.changes.evict_file_paths.push("src/gone.rs".into());
        storage
            .apply_ingest_candidate(eviction)
            .await
            .expect("an eviction-only candidate applies");
        for table in ["nodes", "node_embeddings"] {
            assert_eq!(
                node_windows(&storage, table, prior.core.id.as_str()).await,
                vec![(c1.value(), Some(c2.value()))],
                "{table}: closed at the candidate"
            );
        }
    }

    /// The candidate route's re-version close: a candidate restating a node
    /// with new content closes its prior window, and the candidate's sweep
    /// closes that window's vector at the candidate. No eviction plan covers
    /// this close, so only the sweep can retire the vector.
    #[tokio::test]
    async fn a_reversioning_candidate_closes_the_prior_generation_vector() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let prior = eligible_node("changed", c1);
        let first = digest('a');
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![prior.clone()],
                vec![embedding_write(&prior, vec![1.0, 0.0])],
                first.clone(),
                digest('b'),
            ))
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first, vec![1]))
            .await
            .expect("publish c1");

        let mut next = eligible_node("changed", c2);
        next.core.content = Some("changed content for c2".into());
        storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![next],
                    Vec::new(),
                    digest('c'),
                    digest('d'),
                ),
                2,
            ))
            .await
            .expect("a re-versioning candidate applies");
        assert_eq!(
            node_windows(&storage, "nodes", prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value())), (c2.value(), None)],
            "nodes: the candidate re-versioned the node"
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))],
            "node_embeddings: the candidate that closed the window closed its vector"
        );
    }

    #[tokio::test]
    async fn candidate_file_eviction_rolls_back_with_checkpoint_failure_then_closes_vector_head() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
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
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![prior.clone()],
                vec![embedding_write(&prior, vec![1.0, 0.0])],
                first_digest.clone(),
                digest('e'),
            ))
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
            node_windows(&storage, "nodes", prior.core.id.as_str()).await,
            vec![(c1.value(), None)]
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", prior.core.id.as_str()).await,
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
        eviction.changes.evict_file_paths.push(evicted_path.into());
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_eviction_checkpoint
                 BEFORE UPDATE ON ingest_checkpoints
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
        assert_eq!(
            node_windows(&storage, "nodes", prior.core.id.as_str()).await,
            vec![(c1.value(), None)],
            "structural eviction closure rolled back"
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", prior.core.id.as_str()).await,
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
        assert_eq!(
            node_windows(&storage, "nodes", prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))]
        );
        assert_eq!(
            node_windows(&storage, "node_embeddings", prior.core.id.as_str()).await,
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![eligible_node("one", c1)],
                Vec::new(),
                digest('3'),
                digest('4'),
            ))
            .await
            .expect("first candidate");

        assert!(matches!(
            Storage::apply_ingest_candidate(
                &storage,
                candidate_request(
                    None,
                    c1,
                    vec![eligible_node("other", c1)],
                    Vec::new(),
                    digest('5'),
                    digest('6'),
                ),
            )
            .await,
            Err(StorageError::IngestDigestConflict { .. })
        ));
        assert!(matches!(
            Storage::apply_ingest_candidate(
                &storage,
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("two", c2)],
                    Vec::new(),
                    digest('7'),
                    digest('8'),
                ),
            )
            .await,
            Err(StorageError::IngestInProgress {
                active_candidate,
                requested_candidate,
                ..
            }) if active_candidate == c1.value() && requested_candidate == c2.value()
        ));
        assert_eq!(row_count(&storage, "nodes").await, 1);
    }

    /// A candidate over working rows refuses with the session's band and
    /// writes nothing, even when its pinned epoch is ALSO stale: an edit that
    /// lands mid-ingest moves the epoch too, and the caller must hear about
    /// the open session, not the epoch.
    #[tokio::test]
    async fn working_rows_refuse_candidate_ahead_of_a_stale_epoch() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
        let working = Snapshot::working(1, 3).expect("working");
        storage
            .conn
            .execute(
                "INSERT INTO nodes (
                    scope_kind, artifact_id, branch, node_id, kind, name,
                    version_start, embedding_rejected
                 ) VALUES ('artifact', ?1, ?2, 'open-edit', 'code.Function',
                           'open-edit', ?3, 0)",
                (
                    artifact().artifact_id.to_string(),
                    artifact().branch.to_string(),
                    working.value(),
                ),
            )
            .await
            .expect("open working row");

        let refused = Storage::apply_ingest_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    None,
                    candidate,
                    vec![eligible_node("candidate", candidate)],
                    Vec::new(),
                    digest('5'),
                    digest('6'),
                ),
                99,
            ),
        )
        .await;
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
        assert_eq!(row_count(&storage, "nodes").await, 1, "nothing written");
        assert!(
            storage
                .ingest_checkpoint(&artifact())
                .await
                .expect("checkpoint read")
                .is_none()
        );
    }

    #[tokio::test]
    async fn working_rows_block_candidate_without_writes() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
        storage
            .conn
            .execute(
                "INSERT INTO nodes (
                    scope_kind, artifact_id, branch, node_id, kind, name,
                    version_start, embedding_rejected
                 ) VALUES ('artifact', ?1, ?2, 'stranded', 'code.Function',
                           'stranded', ?3, 0)",
                (
                    artifact().artifact_id.to_string(),
                    artifact().branch.to_string(),
                    candidate.value() + 1,
                ),
            )
            .await
            .expect("stranded working row");

        assert!(matches!(
            Storage::apply_ingest_candidate(
                &storage,
                candidate_request(
                    None,
                    candidate,
                    vec![eligible_node("candidate", candidate)],
                    Vec::new(),
                    digest('5'),
                    digest('6'),
                ),
            )
            .await,
            Err(StorageError::IngestWorkingStateDrift { rows: 1, .. })
        ));
        assert_eq!(row_count(&storage, "nodes").await, 1);
        assert!(
            storage
                .ingest_checkpoint(&artifact())
                .await
                .expect("checkpoint read")
                .is_none()
        );
    }

    #[tokio::test]
    async fn candidate_and_finalize_head_drift_leave_checkpoint_consistent() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        storage
            .upsert_artifact(
                &artifact(),
                &ArtifactMeta {
                    display_name: "Checkpoint".into(),
                    latest_version: c1,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("seed head");

        assert!(matches!(
            Storage::apply_ingest_candidate(
                &storage,
                at_epoch(candidate_request(
                    None,
                    c2,
                    vec![eligible_node("drifted", c2)],
                    Vec::new(),
                    digest('9'),
                    digest('a'),
                ), 1),
            )
            .await,
            Err(StorageError::IngestHeadDrift {
                expected: None,
                actual: Some(actual),
                ..
            }) if actual == c1.value()
        ));
        assert_eq!(row_count(&storage, "nodes").await, 0);

        let request_digest = digest('b');
        storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("valid", c2)],
                    Vec::new(),
                    request_digest.clone(),
                    digest('c'),
                ),
                1,
            ))
            .await
            .expect("apply at exact base");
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

        assert!(matches!(
            Storage::finalize_ingest_candidate(
                &storage,
                finalize_request(c2, request_digest, vec![1]),
            )
            .await,
            Err(StorageError::IngestHeadDrift {
                expected: Some(expected),
                actual: Some(actual),
                ..
            }) if expected == c1.value() && actual == c3.value()
        ));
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            assert!(matches!(
                error,
                StorageError::IngestCheckpointCorrupt { detail, .. }
                    if detail.contains(needle)
            ));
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

        assert!(matches!(
            Storage::ingest_checkpoint(&storage, &artifact()).await,
            Err(StorageError::IngestPayloadVersionUnsupported { found, .. }) if found == unsupported
        ));
    }

    /// THE OPERATOR LOOP over a previous binary's retained FINALIZED receipt:
    /// refuse with zero mutation, clear through `abandon`, ingest again. A
    /// refusal test and a clear test passing apart never prove the loop closes.
    #[tokio::test]
    async fn superseded_finalized_receipt_refuses_then_abandon_reopens_ingest() {
        // Subject is the LEGACY version, derived from the constant: a literal
        // stops naming the legacy case at the next bump.
        let superseded = INGEST_RECEIPT_PAYLOAD_VERSION - 1;
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let first_digest = digest('0');
        storage
            .apply_ingest_candidate(candidate_request(
                None,
                c1,
                vec![eligible_node("first", c1)],
                Vec::new(),
                first_digest.clone(),
                digest('1'),
            ))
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

        let applied = storage
            .apply_ingest_candidate(at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("second", c2)],
                    Vec::new(),
                    digest('2'),
                    digest('4'),
                ),
                epoch_of(&storage, &artifact()).await,
            ))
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        insert_row(&storage, "applied", i64::from(superseded), vec![1], None).await;

        assert!(matches!(
            Storage::ingest_checkpoint(&storage, &artifact()).await,
            Err(StorageError::IngestPayloadVersionUnsupported { found, .. }) if found == superseded
        ));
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
            assert!(matches!(
                error,
                StorageError::IngestCheckpointCorrupt { detail, .. }
                    if detail.contains(needle)
            ));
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
        assert!(matches!(
            error,
            StorageError::IngestCheckpointCorrupt { detail, .. }
                if detail.contains("multiple rows")
        ));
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
            artifact: target.clone(),
            expected_base,
            expected_mutation_epoch,
            candidate,
            publication_mapping: None,
            request_digest,
            write_digest: digest('f'),
            changes,
            embeddings,
            retained_nodes: Vec::new(),
            geometry_effects: Vec::new(),
            authoritative_outbound_sources: Vec::new(),
            retained_summary_invalidations: Vec::new(),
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
        Storage::apply_ingest_candidate(storage, request)
            .await
            .expect("apply published round");
        Storage::finalize_ingest_candidate(
            storage,
            finalize_for(target, candidate, digest(token), vec![token as u8]),
        )
        .await
        .expect("finalize published round");
    }

    /// Every table an ingest candidate can write, in a deterministic order so two
    /// dumps compare exactly. `SELECT *` deliberately: a column added later joins
    /// the residue lock without touching this list.
    const DUMPED_TABLES: [(&str, &str); 8] = [
        (
            "summary_replacements_due",
            "SELECT * FROM summary_replacements_due ORDER BY artifact_id, branch, node_id, version_start, invalidated_at",
        ),
        (
            "snapshots",
            "SELECT * FROM snapshots ORDER BY scope_kind, artifact_id, branch, snapshot",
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

        let ingesting = SqliteStorage::open_local(&path)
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
        let applied = Storage::apply_ingest_candidate(&ingesting, stranded)
            .await
            .expect("strand a candidate");
        assert!(applied.newly_applied);
        assert_ne!(database_dump(&ingesting).await, before);
        // THE CRASH: finalization never runs and the process dies.
        drop(ingesting);

        let recovery = SqliteStorage::open_local(&path)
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
