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
use rusqlite::{Connection, Row};

use crate::apply::{HeldScopeWrite, prevalidate_apply_batch_at, write_prevalidated_batch};
use crate::conn::returned_rows;
use crate::window::{Layout, PerLayout, per_layout};
use crate::writer_cache::with_writer_cache;
use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{
        bump_mutation_epoch, reject_unpublished_committed_state, require_mutation_epoch,
    },
    edge_rows, embedding_rows,
    mapping::{
        duplicate_git_hash_snapshot, record_snapshot_version_in_transaction,
        require_snapshot_version_in_transaction,
    },
    node_rows,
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
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file stamp this build does not know,
    /// read again under the write lock; nothing is written.
    pub async fn apply_ingest_candidate(
        &self,
        request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, SqliteError> {
        let layout = self.layout();
        request.artifact.validate().map_err(|error| {
            SqliteError::CorruptRow(format!(
                "ingest candidate carries invalid artifact key: {error}"
            ))
        })?;
        let this = self.clone();
        let role = self.role;
        let apply_kib = self.conn.apply_cache_kib();
        self.conn
            .with_conn(move |conn| {
                // The apply alone takes the larger writer cache; see
                // [`crate::writer_cache`].
                with_writer_cache(conn, apply_kib, |conn| {
                    let structural_validation = prevalidate_candidate_request(&request);
                    let vector_validation =
                        this.prevalidate_embedding_outcomes(conn, &request.embeddings);

                    let (tx, _) = crate::schema::begin_checked_write(conn, role)?;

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
                    if let Some(state) =
                        Self::working_band_state_on(&tx, layout, &request.artifact)?
                    {
                        return Err(SqliteError::IngestWorkingStateDrift {
                            artifact: request.artifact.clone(),
                            rows: state.row_count,
                            band: state.band,
                        });
                    }
                    require_mutation_epoch(
                        &tx,
                        &request.artifact,
                        request.expected_mutation_epoch,
                    )?;
                    let actual_head = head_in_transaction(&tx, &request.artifact)?;
                    let expected_head = request.expected_base.map(Snapshot::value);
                    if actual_head != expected_head {
                        return Err(SqliteError::IngestHeadDrift {
                            artifact: request.artifact.clone(),
                            expected: expected_head,
                            actual: actual_head,
                        });
                    }
                    reject_unpublished_committed_state(
                        &tx,
                        layout,
                        &request.artifact,
                        expected_head,
                    )?;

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
                    require_closed_edges_open_at_base(&tx, layout, &request)?;
                    let apply_report = write_prevalidated_batch(
                        &tx,
                        layout,
                        &request.changes,
                        batch_version,
                        HeldScopeWrite::Batched,
                    )?;
                    record_retained_summary_replacements(&tx, layout, &request)?;
                    let embedding_report = this.write_prevalidated_embedding_outcomes(
                        &tx,
                        &request.changes.scope,
                        &request.embeddings,
                    )?;

                    store_applied_checkpoint(&tx, &request, apply_report, embedding_report)?;
                    bump_mutation_epoch(&tx, &request.artifact)?;
                    let checkpoint = checkpoint_in_transaction(&tx, &request.artifact)?
                        .ok_or_else(|| {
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
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file stamp this build does not know,
    /// read again under the write lock; nothing is written.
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

        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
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
    /// zero working rows — therefore rows at `snapshot_start = candidate` or
    /// `snapshot_end = candidate` in this artifact scope were written by that TX1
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
    /// [`SqliteError::SchemaTooNew`] for a file stamp this build does not know,
    /// read again under the write lock; nothing is written.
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
        let role = self.role;
        self.conn.with_conn(move |conn| {
        let artifact = &artifact;
        let (tx, _) = crate::schema::begin_checked_write(conn, role)?;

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
        // bare `snapshot_end = ?` would silently reopen their history. The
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
    tx.execute(
        "DELETE FROM summary_replacements_due WHERE scope_kind='artifact' \
         AND artifact_id=?1 AND branch=?2 AND invalidated_at=?3",
        scoped,
    )?;
    // Delete candidate-opened rows BEFORE reopening candidate-closed ones:
    // a same-start restatement can leave a row that is both, and the
    // deletion is the correct outcome for it.
    tx.execute(node_rows::DELETE_STARTED_AT_SQL, scoped)?;
    tx.execute(edge_rows::DELETE_STARTED_AT_SQL, scoped)?;
    tx.execute(node_rows::REOPEN_ENDED_AT_SQL, scoped)?;
    tx.execute(edge_rows::REOPEN_ENDED_AT_SQL, scoped)?;

    // Probed through `tx`, independent of this handle's configured vector
    // capability: an unconfigured recovery handle must still invert history
    // another configured handle wrote. Absent table = vectorless store.
    if embedding_table_in_transaction(tx)? {
        tx.execute(embedding_rows::DELETE_STARTED_AT_SQL, scoped)?;
        tx.execute(embedding_rows::REOPEN_ENDED_AT_SQL, scoped)?;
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

/// The open row [`record_retained_summary_replacements`] reads.
pub(crate) const RETAINED_SUMMARY_ROW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT kind, name, content, locator_json, uuid, enrichment_json FROM nodes \
             WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 \
             AND snapshot_start=?4 AND ",
    w::open!()
));

fn record_retained_summary_replacements(
    tx: &Connection,
    layout: Layout,
    request: &IngestCandidateApply,
) -> Result<(), SqliteError> {
    let mut seen = std::collections::HashSet::new();
    for target in &request.retained_summary_invalidations {
        if !seen.insert(&target.node_id)
            || request
                .expected_base
                .is_none_or(|base| target.expected_snapshot_start > base)
            || target.expected_snapshot_start >= request.candidate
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
            RETAINED_SUMMARY_ROW_SQL.get(layout),
            rusqlite::params![
                request.artifact.artifact_id.as_str(),
                request.artifact.branch.as_str(),
                target.node_id.as_str(),
                target.expected_snapshot_start.value()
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
             (scope_kind, artifact_id, branch, node_id, snapshot_start, generation_uuid, invalidated_at) \
             VALUES ('artifact', ?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![request.artifact.artifact_id.as_str(), request.artifact.branch.as_str(),
                target.node_id.as_str(), target.expected_snapshot_start.value(), target.expected_uuid,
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
    // Every row opens at the candidate, but for one edge row a node keeps:
    // that edge closed at the candidate from its own open row's start, which
    // closes that row in place. Both are this candidate's alone, so abandon
    // still inverts it by the rows that start or end at the candidate;
    // `require_closed_edges_open_at_base` checks that open row in the write.
    for snapshot in request
        .changes
        .nodes
        .iter()
        .map(|node| node.version.snapshot_start)
        .chain(
            request
                .changes
                .edges
                .iter()
                .filter(|edge| edge.version.snapshot_end != Some(request.candidate))
                .map(|edge| edge.version.snapshot_start),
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
        if write.expected_snapshot_start != request.candidate {
            return Err(corrupt(
                &request.artifact,
                format!(
                    "embedding {} anchors snapshot {}, expected candidate {}",
                    write.node_id,
                    write.expected_snapshot_start.value(),
                    request.candidate.value()
                ),
            ));
        }
    }
    prevalidate_apply_batch_at(&request.changes, Some(request.candidate))
}

/// Whether a closed edge was open at the base, as
/// [`require_closed_edges_open_at_base`] reads it.
pub(crate) const CLOSED_EDGE_OPEN_AT_BASE_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT 1 FROM edges
         WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
           AND from_id = ?3 AND to_id = ?4 AND edge_family = ?5 AND relation_kind = ?6
           AND snapshot_start = ?7 AND snapshot_start <= ?8 AND ",
    w::open!()
));

/// Refuses an edge row that closes at the candidate unless the base holds
/// that edge open from the same start. Abandon reopens every row that ends at
/// the candidate, so a close with no open row behind it would come back as an
/// edge that never existed.
fn require_closed_edges_open_at_base(
    tx: &Connection,
    layout: Layout,
    request: &IngestCandidateApply,
) -> Result<(), SqliteError> {
    let closes = request.changes.edges.iter().filter(|edge| {
        edge.version.snapshot_end == Some(request.candidate)
            && edge.version.snapshot_start != request.candidate
    });
    let mut stmt = tx.prepare_cached(CLOSED_EDGE_OPEN_AT_BASE_SQL.get(layout))?;
    for edge in closes {
        let held = match request.expected_base {
            Some(base) => stmt.exists((
                request.artifact.artifact_id.as_str(),
                request.artifact.branch.as_str(),
                edge.from.as_str(),
                edge.to.as_str(),
                edge.edge_family.as_str(),
                edge.relation_kind.as_deref().unwrap_or(""),
                edge.version.snapshot_start.value(),
                base.value(),
            ))?,
            None => false,
        };
        if !held {
            return Err(corrupt(
                &request.artifact,
                format!(
                    "candidate closes edge {} -> {} from {}, which the base does not hold open",
                    edge.from.as_str(),
                    edge.to.as_str(),
                    edge.version.snapshot_start.value()
                ),
            ));
        }
    }
    Ok(())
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
            if scheme == crate::schema::SEMVER_BITPACK_TOKEN {
                return Err(corrupt(
                    artifact,
                    crate::schema::unreadable_bitpack_detail(
                        "ingest_checkpoints",
                        artifact,
                        snapshot,
                        value,
                    ),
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
    use std::sync::{Arc, Mutex};

    use hylla_model::{ConfidenceTier, Edge, EdgeFamily, Node, SnapshotWindow};
    use hylla_storage::{
        ArtifactMeta, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, IngestCandidateApply,
        IngestFinalize, Storage, StorageError,
    };
    use hylla_test_support::rows::{NodeRow, ScopeKey, Window, end_from_stored, open_sql};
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
            expected_snapshot_start: node.version.snapshot_start,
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
            retained_summary_invalidations: Vec::new(),
            embeddings,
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
                    "SELECT snapshot_start, snapshot_end FROM {table}
                     WHERE scope_kind = 'artifact' AND artifact_id = ?1
                       AND branch = ?2 AND node_id = ?3
                     ORDER BY snapshot_start"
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
                end_from_stored(row.get(1).expect("version_end")),
            ));
        }
        windows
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
                    &format!(
                        "SELECT uuid FROM nodes WHERE node_id=?1 AND {open}",
                        open = open_sql("")
                    ),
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
                expected_snapshot_start: c1,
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
                "future" => invalid.retained_summary_invalidations[0].expected_snapshot_start = c2,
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
        assert_eq!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await
                .expect("candidate node")
                .version
                .snapshot_start,
            candidate
        );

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
            version: Some(ReleaseStamp::semver_decimal(42)),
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
            version: Some(ReleaseStamp::semver_decimal(42)),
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
                 VALUES (?1, ?2, ?3, 99, 'semver_decimal', 'different', 'other-hash')",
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
            version: Some(ReleaseStamp::semver_decimal(42)),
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

    /// The windows of every edge row of [`artifact`], in start order.
    async fn edge_windows(storage: &SqliteStorage) -> Vec<(i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM edges
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                 ORDER BY snapshot_start",
                (artifact().artifact_id.as_str(), artifact().branch.as_str()),
            )
            .await
            .expect("window query");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("window row") {
            windows.push((
                row.get(0).expect("snapshot_start"),
                row.get(1).expect("snapshot_end"),
            ));
        }
        windows
    }

    /// A re-ingest that keeps a node may drop one of its edges: the candidate
    /// carries that edge closed at the candidate from its own open row's
    /// start, which closes the row in place and adds none, and abandon opens
    /// it again. The row's older start does not move the candidate's own
    /// eviction, which still closes at the candidate. Any other row that does
    /// not open at the candidate is refused before a write.
    #[tokio::test]
    async fn a_candidate_closes_a_kept_nodes_edge_in_place_and_abandon_reopens_it() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        let alpha = eligible_node("alpha", c1);
        let beta = eligible_node("beta", c1);
        let gone = eligible_node("gone", c1);
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![alpha.clone(), beta.clone(), gone.clone()],
            vec![contains_edge(&alpha, &beta, c1)],
            Vec::new(),
            'a',
        )
        .await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let with_edge = |version: SnapshotWindow| {
            let mut edge = contains_edge(&alpha, &beta, c1);
            edge.version = version;
            let mut request = request_for(
                &artifact(),
                Some(c1),
                epoch,
                c2,
                Vec::new(),
                vec![edge],
                Vec::new(),
                digest('b'),
            );
            request.changes.evict_file_paths.push("gone".into());
            request
        };

        let refused = [
            ("open at its old start", SnapshotWindow::open(c1)),
            (
                "closed past the candidate",
                SnapshotWindow::open(c1).close(c3).expect("forward"),
            ),
        ];
        for (name, version) in refused {
            let error = Storage::apply_ingest_candidate(&storage, with_edge(version))
                .await
                .expect_err(name);
            assert!(
                matches!(error, StorageError::IngestCheckpointCorrupt { .. }),
                "{name}: {error:?}"
            );
            assert_eq!(
                edge_windows(&storage).await,
                vec![(c1.value(), None)],
                "{name}: nothing written"
            );
        }

        let closed = SnapshotWindow::open(c1).close(c2).expect("forward");
        Storage::apply_ingest_candidate(&storage, with_edge(closed))
            .await
            .expect("the close applies");
        assert_eq!(
            edge_windows(&storage).await,
            vec![(c1.value(), Some(c2.value()))],
            "the row closed in place"
        );
        assert_eq!(
            node_windows(&storage, "nodes", gone.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))],
            "the eviction closes at the candidate"
        );
        Storage::abandon_ingest_candidate(&storage, &artifact(), c2)
            .await
            .expect("abandon");
        assert_eq!(
            edge_windows(&storage).await,
            vec![(c1.value(), None)],
            "abandon opens it again"
        );
        assert_eq!(
            node_windows(&storage, "nodes", gone.core.id.as_str()).await,
            vec![(c1.value(), None)],
            "and the evicted row"
        );
    }

    /// A candidate may close an edge in place only where that edge's open row
    /// starts at the base: abandon reopens every row that ends at the
    /// candidate, so a closed row with no open row behind it would come back
    /// as an edge that never existed. Such a row is refused before a write.
    #[tokio::test]
    async fn a_candidate_close_of_an_edge_with_no_open_row_is_refused() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let alpha = eligible_node("alpha", c1);
        let beta = eligible_node("beta", c1);
        let gamma = eligible_node("gamma", c1);
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![alpha.clone(), beta.clone(), gamma.clone()],
            vec![contains_edge(&alpha, &beta, c1)],
            Vec::new(),
            'a',
        )
        .await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let closed = SnapshotWindow::open(c1).close(c2).expect("forward");

        let cases = [
            (
                "an edge the store never held",
                contains_edge(&alpha, &gamma, c1),
            ),
            (
                "the reverse of a held edge",
                contains_edge(&beta, &alpha, c1),
            ),
        ];
        for (name, mut edge) in cases {
            edge.version = closed;
            let request = request_for(
                &artifact(),
                Some(c1),
                epoch,
                c2,
                Vec::new(),
                vec![edge],
                Vec::new(),
                digest('b'),
            );
            let error = Storage::apply_ingest_candidate(&storage, request)
                .await
                .expect_err(name);
            assert!(
                matches!(error, StorageError::IngestCheckpointCorrupt { .. }),
                "{name}: {error:?}"
            );
            assert_eq!(
                edge_windows(&storage).await,
                vec![(c1.value(), None)],
                "{name}: nothing written"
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
                &format!(
                    "SELECT COUNT(node_id) FROM node_embeddings
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1
                   AND branch = ?2 AND node_id = ?3 AND {open}",
                    open = open_sql("")
                ),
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
            .with_conn_once(move |conn| {
                let target = artifact();
                NodeRow::new(
                    ScopeKey::artifact(target.artifact_id.as_str(), target.branch.as_str()),
                    "open-edit",
                    Window::open(working.value()),
                )
                .kind("code.Function")
                .name("open-edit")
                .embedding_rejected(false)
                .insert(conn)?;
                Ok(())
            })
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
            .with_conn_once(move |conn| {
                let target = artifact();
                NodeRow::new(
                    ScopeKey::artifact(target.artifact_id.as_str(), target.branch.as_str()),
                    "stranded",
                    Window::open(candidate.value() + 1),
                )
                .kind("code.Function")
                .name("stranded")
                .embedding_rejected(false)
                .insert(conn)?;
                Ok(())
            })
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
                    Value::Text("semver_decimal".into()),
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
                    Value::Text("semver_decimal".into()),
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
            "SELECT * FROM summary_replacements_due ORDER BY artifact_id, branch, node_id, snapshot_start, invalidated_at",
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
            "SELECT * FROM nodes ORDER BY artifact_id, branch, node_id, snapshot_start",
        ),
        (
            "edges",
            "SELECT * FROM edges
             ORDER BY artifact_id, branch, from_id, to_id, edge_family, relation_kind,
                      snapshot_start",
        ),
        (
            "node_embeddings",
            "SELECT * FROM node_embeddings
             ORDER BY artifact_id, branch, node_id, snapshot_start",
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
                    expected_snapshot_start: c2,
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

    /// Spilled changed pages on the writer since it opened.
    fn cache_spills(conn: &Connection) -> i64 {
        let (mut current, mut highwater) = (0, 0);
        // SAFETY: the handle lives as long as the borrow of `conn`, and the
        // call only writes the two counters into these locals.
        let code = unsafe {
            rusqlite::ffi::sqlite3_db_status(
                conn.handle(),
                rusqlite::ffi::SQLITE_DBSTATUS_CACHE_SPILL,
                &mut current,
                &mut highwater,
                0,
            )
        };
        assert_eq!(code, rusqlite::ffi::SQLITE_OK);
        i64::from(current)
    }

    /// Records the writer's `cache_size` each time the apply stores its
    /// checkpoint, the apply's last write before it commits: a TEMP trigger
    /// on the checkpoint table calls a probe function on the writer.
    fn probe_the_apply_cache(
        conn: &Connection,
        seen: Arc<Mutex<Vec<i64>>>,
    ) -> rusqlite::Result<()> {
        conn.create_scalar_function(
            "probe_apply_cache",
            0,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            move |ctx| {
                // SAFETY: the connection is the writer that runs the trigger,
                // on this thread, and the probe keeps it only for one read.
                let conn = unsafe { ctx.get_connection() }?;
                let size: i64 = conn.pragma_query_value(None, "cache_size", |row| row.get(0))?;
                seen.lock().unwrap().push(size);
                Ok(size)
            },
        )?;
        conn.execute_batch(
            "CREATE TEMP TRIGGER IF NOT EXISTS probe_apply_cache
             AFTER INSERT ON ingest_checkpoints
             BEGIN SELECT probe_apply_cache(); END",
        )
    }

    /// The apply alone takes the raised writer cache, at the size asked: with
    /// it the apply's changed pages stay in memory; without it, or with no
    /// size known, they spill. Either way, and after a refused apply too, the
    /// writer's size comes back and the reader never changes.
    #[tokio::test]
    async fn only_the_apply_raises_the_writer_cache_and_it_comes_back() {
        const BASE_KIB: i64 = 64;
        const RAISED_KIB: i64 = 64 * 1024;
        // An eighth of a 16 GiB machine: 2 GiB.
        const SIXTEEN_GIB_KIB: i64 = 2 << 20;
        fn size(conn: &mut Connection) -> Result<i64, SqliteError> {
            Ok(conn.pragma_query_value(None, "cache_size", |row| row.get(0))?)
        }
        let cases = [
            ("raised", Some(RAISED_KIB), false, -RAISED_KIB),
            (
                "a 16 GiB machine",
                crate::writer_cache::apply_cache_kib(Some(16 << 30)),
                false,
                -SIXTEEN_GIB_KIB,
            ),
            ("not raised", Some(BASE_KIB), true, -BASE_KIB),
            ("memory unknown", None, true, -BASE_KIB),
        ];
        for (name, apply_kib, spills, inside) in cases {
            let dir = tempfile::tempdir().unwrap();
            let mut storage = SqliteStorage::open_local(dir.path().join("cache.db"))
                .await
                .unwrap();
            storage.use_write_ahead_log().await.unwrap();
            storage
                .configure_write_contention(
                    crate::WriteContention::from_millis(0, 3, 0, 0).unwrap(),
                )
                .await
                .unwrap();
            storage.ensure_schema().await.unwrap();
            storage.conn.set_apply_cache_kib(apply_kib);
            storage
                .conn
                .with_conn(|conn| Ok(conn.pragma_update(None, "cache_size", -BASE_KIB)?))
                .await
                .unwrap();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let probe = Arc::clone(&seen);
            storage
                .conn
                .with_conn(move |conn| Ok(probe_the_apply_cache(conn, Arc::clone(&probe))?))
                .await
                .unwrap();
            let reader_before = storage.conn.with_read(size).await.unwrap();
            let spills_before = storage
                .conn
                .with_conn(|conn| Ok(cache_spills(conn)))
                .await
                .unwrap();

            let candidate = Snapshot::committed(1).unwrap();
            let nodes = (0..400)
                .map(|n| eligible_node(&format!("node{n}"), candidate))
                .collect();
            let request =
                candidate_request(None, candidate, nodes, Vec::new(), digest('a'), digest('b'));
            storage.apply_ingest_candidate(request).await.unwrap();
            let spilled = storage
                .conn
                .with_conn(|conn| Ok(cache_spills(conn)))
                .await
                .unwrap()
                - spills_before;
            assert_eq!(spilled > 0, spills, "{name}: {spilled} spills");
            assert_eq!(
                *seen.lock().unwrap(),
                [inside],
                "{name}: writer inside the apply"
            );
            assert_eq!(
                storage.conn.with_conn(size).await.unwrap(),
                -BASE_KIB,
                "{name}: writer after the apply"
            );

            let drifted = candidate_request(
                Some(candidate),
                Snapshot::committed(2).unwrap(),
                Vec::new(),
                Vec::new(),
                digest('c'),
                digest('d'),
            );
            assert!(
                storage.apply_ingest_candidate(drifted).await.is_err(),
                "{name}"
            );
            assert_eq!(
                seen.lock().unwrap().len(),
                1,
                "{name}: a refused apply stores nothing"
            );
            assert_eq!(
                storage.conn.with_conn(size).await.unwrap(),
                -BASE_KIB,
                "{name}: writer after a refused apply"
            );
            assert_eq!(
                storage.conn.with_read(size).await.unwrap(),
                reader_before,
                "{name}: reader"
            );
        }
    }
}
