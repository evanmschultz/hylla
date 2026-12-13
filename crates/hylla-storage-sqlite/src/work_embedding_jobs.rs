use hylla_model::{ArtifactRef, ChangeSetError, NodeError};
use hylla_storage::{WorkEmbeddingDeclarationId, WorkEmbeddingJob, WorkEmbeddingJobState};
use hylla_storage::{
    WorkEmbeddingJobError, WorkEmbeddingJobFence, WorkEmbeddingJobLease,
    validate_work_embedding_now, validate_work_embedding_uuid,
};
use rusqlite::{OptionalExtension, TransactionBehavior};

use crate::window::{PerLayout, per_layout};
use crate::{SqliteError, SqliteStorage};

/// The columns added to the jobs table after its first shape.
const ADDED_JOB_COLUMNS: [(&str, &str); 3] = [
    ("owner_uuid", "TEXT"),
    (
        "fence_epoch",
        "INTEGER NOT NULL DEFAULT 0 CHECK (fence_epoch >= 0)",
    ),
    ("lease_until_ms", "INTEGER"),
];

fn job_columns(conn: &rusqlite::Connection) -> Result<Vec<String>, SqliteError> {
    let mut statement = conn.prepare("PRAGMA table_info(work_embedding_jobs)")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Whether the file already holds every table and column [`ensure_schema`]
/// makes, read from the schema alone.
pub(crate) fn schema_current(conn: &rusqlite::Connection) -> Result<bool, SqliteError> {
    let columns = job_columns(conn)?;
    if !ADDED_JOB_COLUMNS
        .iter()
        .all(|(column, _)| columns.iter().any(|existing| existing == column))
    {
        return Ok(false);
    }
    let results: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='work_embedding_job_results'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if !results.is_some_and(|definition| definition.contains("'published'")) {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT count(*) = 1 FROM sqlite_master WHERE type='table' AND name='work_embedding_coverage'",
        [],
        |row| row.get(0),
    )?)
}

/// Makes the board embedding queue's tables. A file that already holds them
/// as written takes no lock and no write; otherwise one immediate transaction
/// makes what is missing.
pub(crate) fn ensure_schema(conn: &mut rusqlite::Connection) -> Result<(), SqliteError> {
    if schema_current(conn)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(concat!(
        "CREATE TABLE IF NOT EXISTS work_embedding_jobs (
            uuid TEXT NOT NULL PRIMARY KEY ",
        hylla_sqlite::uuid_v4_default!(),
        ",
            artifact_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            declaration_id TEXT NOT NULL,
            state TEXT NOT NULL DEFAULT 'pending' CHECK (state = 'pending'),
            UNIQUE (artifact_id, branch, declaration_id)
        );"
    ))?;
    // Additive changes preserve admitted UUIDs and the existing coalescing index.
    let columns = job_columns(&tx)?;
    for (column, declaration) in ADDED_JOB_COLUMNS {
        if !columns.iter().any(|existing| existing == column) {
            tx.execute_batch(&format!(
                "ALTER TABLE work_embedding_jobs ADD COLUMN {column} {declaration}"
            ))?;
        }
    }
    tx.execute_batch(concat!(
        "CREATE TABLE IF NOT EXISTS work_embedding_job_results (
            uuid TEXT NOT NULL PRIMARY KEY ",
        hylla_sqlite::uuid_v4_default!(),
        ",
            job_uuid TEXT NOT NULL REFERENCES work_embedding_jobs(uuid),
            attempt_uuid TEXT NOT NULL UNIQUE,
            payload TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('accepted','published','cas_refused'))
        );"
    ))?;
    let definition: String = tx.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name='work_embedding_job_results'",
        [],
        |row| row.get(0),
    )?;
    if !definition.contains("'published'") {
        tx.execute_batch(concat!(
            "CREATE TABLE work_embedding_job_results_publication (
                uuid TEXT NOT NULL PRIMARY KEY ", hylla_sqlite::uuid_v4_default!(),
            ", job_uuid TEXT NOT NULL REFERENCES work_embedding_jobs(uuid),
                attempt_uuid TEXT NOT NULL UNIQUE, payload TEXT NOT NULL,
                state TEXT NOT NULL CHECK (state IN ('accepted','published','cas_refused')));
             INSERT INTO work_embedding_job_results_publication(uuid,job_uuid,attempt_uuid,payload,state)
                SELECT uuid,job_uuid,attempt_uuid,payload,state FROM work_embedding_job_results;
             DROP TABLE work_embedding_job_results;
             ALTER TABLE work_embedding_job_results_publication RENAME TO work_embedding_job_results;"
        ))?;
    }
    tx.execute_batch(concat!(
        "CREATE TABLE IF NOT EXISTS work_embedding_coverage (
            uuid TEXT NOT NULL PRIMARY KEY ", hylla_sqlite::uuid_v4_default!(),
        ", result_uuid TEXT NOT NULL REFERENCES work_embedding_job_results(uuid),
            artifact_id TEXT NOT NULL, branch TEXT NOT NULL, declaration_id TEXT NOT NULL,
            node_id TEXT NOT NULL, facet TEXT NOT NULL CHECK (facet='content'),
            snapshot_start INTEGER NOT NULL, content_fingerprint TEXT NOT NULL,
            UNIQUE(artifact_id,branch,declaration_id,node_id,facet,snapshot_start,content_fingerprint)
        );"
    ))?;
    tx.commit()?;
    Ok(())
}

fn check_fence(
    conn: &rusqlite::Connection,
    fence: &WorkEmbeddingJobFence,
    now_ms: i64,
) -> Result<(), SqliteError> {
    validate_work_embedding_now(now_ms)?;
    validate_work_embedding_uuid(&fence.job_uuid)?;
    validate_work_embedding_uuid(&fence.owner_uuid)?;
    let matches: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_embedding_jobs WHERE uuid=?1 AND owner_uuid=?2
         AND fence_epoch=?3 AND lease_until_ms=?4 AND lease_until_ms>?5 AND state='pending')",
        rusqlite::params![
            fence.job_uuid,
            fence.owner_uuid,
            fence.epoch,
            fence.lease_until_ms,
            now_ms
        ],
        |row| row.get(0),
    )?;
    if !matches || fence.epoch <= 0 {
        return Err(WorkEmbeddingJobError::StaleFence.into());
    }
    Ok(())
}

fn read_result(
    conn: &rusqlite::Connection,
    job_uuid: &str,
    attempt_uuid: &str,
) -> Result<Option<hylla_storage::WorkEmbeddingJobResult>, SqliteError> {
    let row: Option<(String, String, String, String)> = conn.query_row(
        "SELECT uuid,job_uuid,payload,state FROM work_embedding_job_results WHERE attempt_uuid=?",
        [attempt_uuid], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).optional()?;
    let Some((uuid, stored_job, payload, state)) = row else {
        return Ok(None);
    };
    if stored_job != job_uuid {
        return Err(WorkEmbeddingJobError::CrossJob.into());
    }
    let batch: hylla_storage::WorkEmbeddingAcceptedBatch =
        serde_json::from_str(&payload).map_err(|_| WorkEmbeddingJobError::InvalidResult)?;
    validate_work_embedding_uuid(&uuid)?;
    if batch.job_uuid != job_uuid || batch.attempt_uuid != attempt_uuid {
        return Err(WorkEmbeddingJobError::InvalidResult.into());
    }
    let state = match state.as_str() {
        "accepted" => hylla_storage::WorkEmbeddingResultState::Accepted,
        "published" => hylla_storage::WorkEmbeddingResultState::Published,
        "cas_refused" => hylla_storage::WorkEmbeddingResultState::CasRefused,
        _ => return Err(WorkEmbeddingJobError::InvalidResult.into()),
    };
    Ok(Some(hylla_storage::WorkEmbeddingJobResult {
        uuid,
        batch,
        state,
    }))
}

/// A single-use work publication. Only the settings owner supplies its guard turn.
pub struct BoardEmbeddingPublication {
    storage: SqliteStorage,
    fence: WorkEmbeddingJobFence,
    attempt_uuid: String,
    scope: ArtifactRef,
    declaration: WorkEmbeddingDeclarationId,
    now_ms: i64,
}

impl BoardEmbeddingPublication {
    /// Settings exclusion, authoritative resolution and work commit share one blocking turn.
    ///
    /// # Errors
    /// [`BoardEmbeddingPublicationError::Storage`](crate::BoardEmbeddingPublicationError::Storage)
    /// holding [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an
    /// unsupported work file stamp, read again under the write lock; nothing is written.
    pub async fn publish(
        self,
        participant: crate::BoardEmbeddingSettings,
        captured: hylla_model::BoardEmbeddingIdentity,
    ) -> Result<
        hylla_sqlite::PairOutcome<hylla_storage::WorkEmbeddingJobResult>,
        hylla_sqlite::PairError<crate::BoardEmbeddingPublicationError>,
    > {
        use crate::BoardEmbeddingPublicationError as Error;
        let work = self.storage.conn.publication_seam().clone();
        let settings_policy = participant.policy;
        let outcome = participant
            .connection
            .with_pair(&work, move |settings, work| {
                crate::contention::begin_immediate(settings, settings_policy, "settings.db", None)?;
                if crate::BoardEmbeddingSettings::read_identity(settings)? != captured {
                    return Err(Error::Changed);
                }
                if captured.declaration_digest() != self.declaration.as_str() {
                    return Err(Error::UnrelatedDeclaration);
                }
                self.storage
                    .conn
                    .begin_publication(work, self.storage.role)?;
                let value = self.storage.publish_accepted_body(
                    work,
                    &self.fence,
                    &self.attempt_uuid,
                    &self.scope,
                    &self.declaration,
                    self.now_ms,
                )?;
                work.execute_batch("COMMIT")?;
                // A committed work value remains authoritative if releasing settings fails.
                let release = settings
                    .execute_batch("ROLLBACK")
                    .map_err(hylla_sqlite::Fault::from);
                Ok::<_, Error>((value, release))
            })
            .await?;
        let (value, release) = outcome.value;
        let [settings_cleanup, work_cleanup] = outcome.cleanup;
        Ok(hylla_sqlite::PairOutcome {
            value,
            cleanup: [release.and(settings_cleanup), work_cleanup],
        })
    }
}

/// The open node row of a job, as [`SqliteStorage::work_embedding_coverage`]
/// reads it.
pub(crate) const JOB_OPEN_NODE_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT n.snapshot_start, n.locator_json, CAST(n.kind AS BLOB),
                        CAST(n.name AS BLOB), CAST(n.content AS BLOB)
                     FROM nodes n JOIN work_embedding_jobs j
                        ON n.artifact_id=j.artifact_id AND n.branch=j.branch
                     WHERE j.uuid=?1 AND n.scope_kind='artifact' AND n.node_id=?2
                        AND ",
    w::open!("n.")
));

impl SqliteStorage {
    /// Publishes only the durable attempt under its current lease and captured admission.
    /// This does not establish freshness against a separate settings database.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn publish_work_embedding_accepted_attempt(
        &self,
        fence: &WorkEmbeddingJobFence,
        attempt_uuid: &str,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, SqliteError> {
        self.require_work_embedding_schema()?;
        validate_work_embedding_uuid(attempt_uuid)?;
        let fence = fence.clone();
        let attempt_uuid = attempt_uuid.to_owned();
        let scope = scope.clone();
        let declaration = declaration.clone();
        let this = self.clone();
        self.conn
            .with_conn(move |conn| {
                this.publish_accepted_in_turn(
                    conn,
                    &fence,
                    &attempt_uuid,
                    &scope,
                    &declaration,
                    now_ms,
                )
            })
            .await
    }

    fn publish_accepted_in_turn(
        &self,
        conn: &mut rusqlite::Connection,
        fence: &WorkEmbeddingJobFence,
        attempt_uuid: &str,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, SqliteError> {
        let (tx, _) = crate::schema::begin_checked_write(conn, self.role)?;
        let result =
            self.publish_accepted_body(&tx, fence, attempt_uuid, scope, declaration, now_ms)?;
        tx.commit()?;
        Ok(result)
    }

    fn publish_accepted_body(
        &self,
        tx: &rusqlite::Connection,
        fence: &WorkEmbeddingJobFence,
        attempt_uuid: &str,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, SqliteError> {
        check_fence(tx, fence, now_ms)?;
        let admitted: (String, String, String) = tx.query_row(
            "SELECT artifact_id,branch,declaration_id FROM work_embedding_jobs WHERE uuid=?",
            [&fence.job_uuid],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if admitted
            != (
                scope.artifact_id.to_string(),
                scope.branch.to_string(),
                declaration.as_str().to_owned(),
            )
        {
            return Err(WorkEmbeddingJobError::AdmissionMismatch.into());
        }
        let mut result = read_result(tx, &fence.job_uuid, attempt_uuid)?
            .ok_or(WorkEmbeddingJobError::NotFound)?;
        if result.state != hylla_storage::WorkEmbeddingResultState::Accepted {
            return Ok(result);
        }
        if result.batch.writes.is_empty()
            || result.batch.writes.iter().any(|write| {
                write.facet != hylla_model::EmbeddingFacet::Content
                    || write.expected_snapshot_start.value() < 0
                    || crate::apply::is_gdd_working_band(write.expected_snapshot_start)
            })
        {
            // The content anchor does not identify summary bytes. Summary publication
            // needs a distinct durable summary anchor before it can be safe.
            return Err(WorkEmbeddingJobError::InvalidResult.into());
        }
        let prefix = format!("{scope}/");
        if result
            .batch
            .writes
            .iter()
            .any(|write| !write.node_id.as_str().starts_with(&prefix))
        {
            return Err(WorkEmbeddingJobError::AdmissionMismatch.into());
        }
        self.prevalidate_embedding_outcomes(tx, &result.batch.writes)?;
        // A savepoint keeps even a late writer refusal from publishing a sibling.
        tx.execute_batch("SAVEPOINT publish_attempt")?;
        let state = match self.write_prevalidated_embedding_outcomes(
            tx,
            &hylla_model::Scope::Artifact(scope.clone()),
            &result.batch.writes,
        ) {
            Ok(_) => "published",
            Err(SqliteError::CasDrift {
                cause:
                    hylla_storage::CasDriftCause::TargetAbsent
                    | hylla_storage::CasDriftCause::AnchorDrift,
                ..
            }) => {
                tx.execute_batch("ROLLBACK TO publish_attempt")?;
                "cas_refused"
            }
            Err(error) => return Err(error),
        };
        tx.execute_batch("RELEASE publish_attempt")?;
        if state == "published" {
            for write in &result.batch.writes {
                if matches!(write.outcome, hylla_storage::EmbeddingOutcome::Embedded(_)) {
                    tx.execute(
                            "INSERT INTO work_embedding_coverage(result_uuid,artifact_id,branch,declaration_id,node_id,facet,snapshot_start,content_fingerprint)
                             VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(artifact_id,branch,declaration_id,node_id,facet,snapshot_start,content_fingerprint)
                             DO UPDATE SET result_uuid=excluded.result_uuid",
                            rusqlite::params![result.uuid, scope.artifact_id.as_str(), scope.branch.as_str(), declaration.as_str(),
                                write.node_id.as_str(), write.facet.as_str(), write.expected_snapshot_start.value(),
                                write.expected_content_fingerprint.as_str()],
                        )?;
                }
            }
        }
        let changed = tx.execute(
            "UPDATE work_embedding_job_results SET state=? WHERE uuid=? AND state='accepted'",
            rusqlite::params![state, result.uuid],
        )?;
        if changed != 1 {
            return Err(WorkEmbeddingJobError::InvalidResult.into());
        }
        result.state = if state == "published" {
            hylla_storage::WorkEmbeddingResultState::Published
        } else {
            hylla_storage::WorkEmbeddingResultState::CasRefused
        };
        Ok(result)
    }

    /// Captures one publication without exposing a connection to the work graph.
    pub fn board_embedding_publication(
        &self,
        fence: WorkEmbeddingJobFence,
        attempt_uuid: String,
        scope: ArtifactRef,
        declaration: WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<BoardEmbeddingPublication, SqliteError> {
        self.require_work_embedding_schema()?;
        validate_work_embedding_uuid(&attempt_uuid)?;
        Ok(BoardEmbeddingPublication {
            storage: self.clone(),
            fence,
            attempt_uuid,
            scope,
            declaration,
            now_ms,
        })
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn checkpoint_work_embedding_result(
        &self,
        fence: &WorkEmbeddingJobFence,
        batch: hylla_storage::WorkEmbeddingAcceptedBatch,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, SqliteError> {
        self.require_work_embedding_schema()?;
        validate_work_embedding_uuid(&batch.attempt_uuid)?;
        if batch.job_uuid != fence.job_uuid {
            return Err(WorkEmbeddingJobError::CrossJob.into());
        }
        if batch.writes.is_empty() {
            return Err(WorkEmbeddingJobError::EmptyBatch.into());
        }
        let fence = fence.clone();
        let this = self.clone();
        let role = self.role;
        self.conn.with_conn(move |conn| {
            let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
            check_fence(&tx, &fence, now_ms)?;
            this.prevalidate_embedding_outcomes(&tx, &batch.writes)?;
            if batch.writes.iter().any(|write| {
                write.expected_snapshot_start.value() < 0
                    || crate::apply::is_gdd_working_band(write.expected_snapshot_start)
            }) {
                return Err(WorkEmbeddingJobError::InvalidResult.into());
            }
            let payload = serde_json::to_string(&batch)
                .map_err(|_| WorkEmbeddingJobError::InvalidResult)?;
            if let Some(original) = read_result(&tx, &fence.job_uuid, &batch.attempt_uuid)? {
                let original_payload: String = tx.query_row(
                    "SELECT payload FROM work_embedding_job_results WHERE uuid=?", [&original.uuid], |row| row.get(0),
                )?;
                if original_payload != payload {
                    return Err(WorkEmbeddingJobError::AttemptConflict.into());
                }
                tx.commit()?;
                return Ok(original);
            }
            tx.execute(
                "INSERT INTO work_embedding_job_results(job_uuid,attempt_uuid,payload,state) VALUES (?,?,?,'accepted')",
                rusqlite::params![batch.job_uuid, batch.attempt_uuid, payload],
            )?;
            let result = read_result(&tx, &fence.job_uuid, &batch.attempt_uuid)?
                .ok_or(WorkEmbeddingJobError::InvalidResult)?;
            tx.commit()?;
            Ok(result)
        }).await
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn work_embedding_result(
        &self,
        fence: &WorkEmbeddingJobFence,
        attempt_uuid: &str,
        now_ms: i64,
    ) -> Result<Option<hylla_storage::WorkEmbeddingJobResult>, SqliteError> {
        self.require_work_embedding_schema()?;
        validate_work_embedding_uuid(attempt_uuid)?;
        let fence = fence.clone();
        let attempt_uuid = attempt_uuid.to_owned();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                check_fence(&tx, &fence, now_ms)?;
                let result = read_result(&tx, &fence.job_uuid, &attempt_uuid)?;
                tx.commit()?;
                Ok(result)
            })
            .await
    }

    /// Drains recoverable attempts without requiring the worker to remember their identities.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn accepted_work_embedding_results(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<Vec<hylla_storage::WorkEmbeddingJobResult>, SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                check_fence(&tx, &fence, now_ms)?;
                let attempts = {
                    let mut statement = tx.prepare(
                        "SELECT attempt_uuid FROM work_embedding_job_results
                     WHERE job_uuid=? AND state='accepted' ORDER BY attempt_uuid",
                    )?;
                    let rows =
                        statement.query_map([&fence.job_uuid], |row| row.get::<_, String>(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                let mut results = Vec::with_capacity(attempts.len());
                for attempt in attempts {
                    validate_work_embedding_uuid(&attempt)?;
                    results.push(
                        read_result(&tx, &fence.job_uuid, &attempt)?
                            .ok_or(WorkEmbeddingJobError::InvalidResult)?,
                    );
                }
                tx.commit()?;
                Ok(results)
            })
            .await
    }

    /// A published receipt covers only the admitted declaration and the current node anchor.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn work_embedding_coverage(
        &self,
        fence: &WorkEmbeddingJobFence,
        key: &hylla_storage::WorkEmbeddingCoverageKey,
        now_ms: i64,
    ) -> Result<bool, SqliteError> {
        let layout = self.layout();
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        let key = key.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                check_fence(&tx, &fence, now_ms)?;
                let covered: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM work_embedding_coverage c
                 JOIN work_embedding_jobs j ON j.artifact_id=c.artifact_id
                    AND j.branch=c.branch AND j.declaration_id=c.declaration_id
                 JOIN work_embedding_job_results r ON r.uuid=c.result_uuid AND r.job_uuid=j.uuid
                 WHERE j.uuid=?1 AND r.state='published' AND c.node_id=?2 AND c.facet=?3
                    AND c.snapshot_start=?4 AND c.content_fingerprint=?5)",
                    rusqlite::params![
                        fence.job_uuid,
                        key.node_id.as_str(),
                        key.facet.as_str(),
                        key.snapshot_start.value(),
                        key.content_fingerprint.as_str()
                    ],
                    |row| row.get(0),
                )?;
                let current = if covered {
                    let mut statement = tx.prepare(JOB_OPEN_NODE_SQL.get(layout))?;
                    let mut rows =
                        statement.query(rusqlite::params![fence.job_uuid, key.node_id.as_str()])?;
                    let matches = if let Some(row) = rows.next()? {
                        let snapshot_start: i64 = row.get(0)?;
                        let locator = row
                            .get::<_, Option<String>>(1)?
                            .as_deref()
                            .map(serde_json::from_str::<hylla_model::Locator>)
                            .transpose()?;
                        let kind = crate::text::blob_text(row, 2, "kind")?
                            .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".into()))?;
                        let name = crate::text::blob_text(row, 3, "name")?
                            .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".into()))?;
                        let content = crate::text::blob_text(row, 4, "content")?;
                        snapshot_start == key.snapshot_start.value()
                            && hylla_model::content_fingerprint(
                                &kind,
                                &name,
                                content.as_deref(),
                                locator.as_ref(),
                            ) == key.content_fingerprint
                    } else {
                        false
                    };
                    if rows.next()?.is_some() {
                        return Err(SqliteError::CasDrift {
                            id: key.node_id.clone(),
                            cause: hylla_storage::CasDriftCause::CorruptHistory,
                            detail: "embedding coverage target has multiple open node rows".into(),
                        });
                    }
                    matches
                } else {
                    false
                };
                tx.commit()?;
                Ok(current)
            })
            .await
    }

    /// Relinquishes only this live ownership token without losing recovery data or epoch history.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn release_work_embedding_job(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                check_fence(&tx, &fence, now_ms)?;
                let changed = tx.execute(
                    "UPDATE work_embedding_jobs SET owner_uuid=NULL,lease_until_ms=NULL
                 WHERE uuid=?1 AND owner_uuid=?2 AND fence_epoch=?3
                    AND lease_until_ms=?4 AND lease_until_ms>?5 AND state='pending'",
                    rusqlite::params![
                        fence.job_uuid,
                        fence.owner_uuid,
                        fence.epoch,
                        fence.lease_until_ms,
                        now_ms
                    ],
                )?;
                if changed != 1 {
                    return Err(WorkEmbeddingJobError::StaleFence.into());
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    fn require_work_embedding_schema(&self) -> Result<(), SqliteError> {
        self.refuse_on_compact("the board embedding queue")?;
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(SqliteError::WorkEmbeddingJobSchemaRequired);
        }
        Ok(())
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn claim_work_embedding_job(
        &self,
        job_uuid: &str,
        owner_uuid: &str,
        lease: WorkEmbeddingJobLease,
    ) -> Result<WorkEmbeddingJobFence, SqliteError> {
        self.require_work_embedding_schema()?;
        validate_work_embedding_uuid(job_uuid)?;
        validate_work_embedding_uuid(owner_uuid)?;
        lease.validate()?;
        let job_uuid = job_uuid.to_owned();
        let owner_uuid = owner_uuid.to_owned();
        let role = self.role;
        self.conn.with_conn(move |conn| {
            let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
            let current: Option<(i64, Option<i64>)> = tx.query_row(
                "SELECT fence_epoch,lease_until_ms FROM work_embedding_jobs WHERE uuid=? AND state='pending'",
                [&job_uuid], |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            let (epoch, expiry) = current.ok_or(WorkEmbeddingJobError::NotFound)?;
            if expiry.is_some_and(|expiry| expiry > lease.now_ms) {
                return Err(WorkEmbeddingJobError::OwnerActive.into());
            }
            let epoch = epoch.checked_add(1).ok_or(WorkEmbeddingJobError::EpochExhausted)?;
            tx.execute(
                "UPDATE work_embedding_jobs SET owner_uuid=?1,fence_epoch=?2,lease_until_ms=?3 WHERE uuid=?4",
                rusqlite::params![owner_uuid, epoch, lease.lease_until_ms, job_uuid],
            )?;
            tx.commit()?;
            Ok(WorkEmbeddingJobFence { job_uuid: job_uuid.clone(), owner_uuid: owner_uuid.clone(), epoch, lease_until_ms: lease.lease_until_ms })
        }).await
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn renew_work_embedding_job(
        &self,
        fence: &WorkEmbeddingJobFence,
        lease: WorkEmbeddingJobLease,
    ) -> Result<WorkEmbeddingJobFence, SqliteError> {
        self.require_work_embedding_schema()?;
        lease.validate()?;
        let fence = fence.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                check_fence(&tx, &fence, lease.now_ms)?;
                if lease.lease_until_ms <= fence.lease_until_ms {
                    return Err(WorkEmbeddingJobError::InvalidLease.into());
                }
                let epoch = fence
                    .epoch
                    .checked_add(1)
                    .ok_or(WorkEmbeddingJobError::EpochExhausted)?;
                tx.execute(
                    "UPDATE work_embedding_jobs SET fence_epoch=?1,lease_until_ms=?2 WHERE uuid=?3",
                    rusqlite::params![epoch, lease.lease_until_ms, fence.job_uuid],
                )?;
                tx.commit()?;
                Ok(WorkEmbeddingJobFence {
                    epoch,
                    lease_until_ms: lease.lease_until_ms,
                    ..fence.clone()
                })
            })
            .await
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn validate_work_embedding_job_fence(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                check_fence(&tx, &fence, now_ms)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Coalesces intent in this store without publishing vectors or readiness.
    ///
    /// # Errors
    /// Refuses uninitialized Work stores, malformed scopes and database failures.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn admit_work_embedding_job(
        &self,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
    ) -> Result<WorkEmbeddingJob, SqliteError> {
        scope.validate().map_err(|error| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(error)))
        })?;
        self.require_work_embedding_schema()?;
        let scope = scope.clone();
        let declaration = declaration.clone();
        let role = self.role;
        self.conn.with_conn(move |conn| {
            let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
            let key = (scope.artifact_id.as_str(), scope.branch.as_str(), declaration.as_str());
            tx.execute(
                "INSERT INTO work_embedding_jobs (artifact_id,branch,declaration_id) VALUES (?,?,?)
                 ON CONFLICT(artifact_id,branch,declaration_id) DO NOTHING",
                key,
            )?;
            let uuid = tx.query_row(
                "SELECT uuid FROM work_embedding_jobs WHERE artifact_id=? AND branch=? AND declaration_id=? AND state='pending'",
                key,
                |row| row.get(0),
            )?;
            tx.commit()?;
            Ok(WorkEmbeddingJob { uuid, state: WorkEmbeddingJobState::Pending })
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATTEMPT: &str = "33333333-3333-4333-8333-333333333333";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";

    async fn accepted_result_fixture() -> (
        SqliteStorage,
        WorkEmbeddingJobFence,
        hylla_storage::WorkEmbeddingJobResult,
    ) {
        let store = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .unwrap();
        store.ensure_schema().await.unwrap();
        store.ensure_work_receipt_schema().await.unwrap();
        store
            .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
            .unwrap();
        store.ensure_vector_schema().await.unwrap();
        let scope = ArtifactRef::new("hylla.work", "main").unwrap();
        let declaration = WorkEmbeddingDeclarationId::parse("a".repeat(64)).unwrap();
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
            version: hylla_model::SnapshotWindow::open(
                hylla_model::Snapshot::committed(1).unwrap(),
            ),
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
        let batch = hylla_storage::WorkEmbeddingAcceptedBatch {
            job_uuid: job.uuid,
            attempt_uuid: ATTEMPT.into(),
            writes: vec![hylla_storage::EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: hylla_model::EmbeddingFacet::Content,
                expected_snapshot_start: hylla_model::Snapshot::committed(1).unwrap(),
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: hylla_storage::EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
            }],
        };
        let saved = store
            .checkpoint_work_embedding_result(&fence, batch, 11)
            .await
            .unwrap();
        let control = store
            .work_embedding_result(&fence, ATTEMPT, 11)
            .await
            .unwrap()
            .unwrap();
        assert!(control == saved);
        (store, fence, saved)
    }

    async fn assert_payload_identity_rejected(job_mismatch: bool) {
        let (store, fence, saved) = accepted_result_fixture().await;
        let mut malformed = saved.batch.clone();
        if job_mismatch {
            malformed.job_uuid = OTHER.into();
        } else {
            malformed.attempt_uuid = OTHER.into();
        }
        let payload = serde_json::to_string(&malformed).unwrap();
        store
            .conn
            .with_conn(move |conn| -> Result<(), SqliteError> {
                assert_eq!(
                    conn.execute(
                        "UPDATE work_embedding_job_results SET payload=?1 WHERE attempt_uuid=?2",
                        rusqlite::params![payload, ATTEMPT],
                    )?,
                    1
                );
                Ok(())
            })
            .await
            .unwrap();
        assert!(matches!(
            store.work_embedding_result(&fence, ATTEMPT, 11).await,
            Err(SqliteError::WorkEmbeddingJob(
                WorkEmbeddingJobError::InvalidResult
            ))
        ));
        let payload = serde_json::to_string(&saved.batch).unwrap();
        store
            .conn
            .with_conn(move |conn| -> Result<(), SqliteError> {
                assert_eq!(
                    conn.execute(
                        "UPDATE work_embedding_job_results SET payload=?1 WHERE attempt_uuid=?2",
                        rusqlite::params![payload, ATTEMPT],
                    )?,
                    1
                );
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            store
                .work_embedding_result(&fence, ATTEMPT, 11)
                .await
                .unwrap()
                .unwrap()
                == saved
        );
    }

    #[tokio::test]
    async fn accepted_schema_upgrade_preserves_payload_uuid_and_attempt_identity() {
        let (store, fence, saved) = accepted_result_fixture().await;
        store
            .conn
            .with_conn(move |conn| -> Result<(), SqliteError> {
                // Model the exact accepted-only schema while retaining its real payload.
                conn.execute_batch(concat!(
                    "DROP TABLE work_embedding_coverage;
                 CREATE TABLE accepted_only (
                    uuid TEXT NOT NULL PRIMARY KEY ",
                    hylla_sqlite::uuid_v4_default!(),
                    ", job_uuid TEXT NOT NULL REFERENCES work_embedding_jobs(uuid),
                    attempt_uuid TEXT NOT NULL UNIQUE, payload TEXT NOT NULL,
                    state TEXT NOT NULL CHECK (state = 'accepted'));
                 INSERT INTO accepted_only SELECT * FROM work_embedding_job_results;
                 DROP TABLE work_embedding_job_results;
                 ALTER TABLE accepted_only RENAME TO work_embedding_job_results;"
                ))?;
                ensure_schema(conn)?;
                ensure_schema(conn)?;
                Ok(())
            })
            .await
            .unwrap();
        let recovered = store
            .work_embedding_result(&fence, ATTEMPT, 12)
            .await
            .unwrap()
            .unwrap();
        assert!(recovered == saved);
        let published = store
            .publish_work_embedding_accepted_attempt(
                &fence,
                ATTEMPT,
                &ArtifactRef::new("hylla.work", "main").unwrap(),
                &WorkEmbeddingDeclarationId::parse("a".repeat(64)).unwrap(),
                12,
            )
            .await
            .unwrap();
        assert_eq!(published.uuid, saved.uuid);
        assert_eq!(
            published.state,
            hylla_storage::WorkEmbeddingResultState::Published
        );
    }

    #[tokio::test]
    async fn persisted_payload_job_mismatch_alone_is_invalid_result() {
        assert_payload_identity_rejected(true).await;
    }

    #[tokio::test]
    async fn persisted_payload_attempt_mismatch_alone_is_invalid_result() {
        assert_payload_identity_rejected(false).await;
    }

    #[tokio::test]
    async fn persisted_result_state_check_refuses_invalid_state_and_preserves_control() {
        let (store, fence, saved) = accepted_result_fixture().await;
        store
            .conn
            .with_conn(move |conn| -> Result<(), SqliteError> {
                let error = conn.execute(
                "UPDATE work_embedding_job_results SET state='pending' WHERE attempt_uuid=?",
                [ATTEMPT],
            ).unwrap_err();
                assert!(matches!(error, rusqlite::Error::SqliteFailure(ref code, _)
                if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK));
                let state: String = conn.query_row(
                    "SELECT state FROM work_embedding_job_results WHERE attempt_uuid=?",
                    [ATTEMPT],
                    |row| row.get(0),
                )?;
                assert_eq!(state, "accepted");
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            store
                .work_embedding_result(&fence, ATTEMPT, 11)
                .await
                .unwrap()
                .unwrap()
                == saved
        );
    }

    #[tokio::test]
    async fn pending_row_upgrade_preserves_uuid_and_coalescing_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.db");
        let store = SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
            .await
            .unwrap();
        store.ensure_schema().await.unwrap();
        let uuid = "33333333-3333-4333-8333-333333333333";
        let declaration = WorkEmbeddingDeclarationId::parse("a".repeat(64)).unwrap();
        let identity = declaration.as_str().to_owned();
        store.conn.with_conn(move |conn| -> Result<(), SqliteError> {
            conn.execute_batch(concat!(
                "CREATE TABLE work_embedding_jobs (uuid TEXT NOT NULL PRIMARY KEY ",
                hylla_sqlite::uuid_v4_default!(),
                ", artifact_id TEXT NOT NULL, branch TEXT NOT NULL, declaration_id TEXT NOT NULL,
                 state TEXT NOT NULL DEFAULT 'pending' CHECK (state='pending'),
                 UNIQUE(artifact_id,branch,declaration_id));"
            ))?;
            conn.execute(
                "INSERT INTO work_embedding_jobs(uuid,artifact_id,branch,declaration_id) VALUES (?1,'hylla.work','main',?2)",
                rusqlite::params![uuid, identity],
            )?;
            Ok(())
        }).await.unwrap();
        drop(store);
        let store = SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
            .await
            .unwrap();
        store.ensure_work_receipt_schema().await.unwrap();
        let scope = ArtifactRef::new("hylla.work", "main").unwrap();
        let job = store
            .admit_work_embedding_job(&scope, &declaration)
            .await
            .unwrap();
        assert_eq!(job.uuid, uuid);
        let unclaimed = store.conn.with_conn(move |conn| -> Result<_, SqliteError> {
            Ok(conn.query_row(
                "SELECT owner_uuid,fence_epoch,lease_until_ms FROM work_embedding_jobs WHERE uuid=?",
                [uuid], |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?, row.get::<_, Option<i64>>(2)?)),
            )?)
        }).await.unwrap();
        assert_eq!(unclaimed, (None, 0, None));
        let fence = store
            .claim_work_embedding_job(
                uuid,
                "11111111-1111-4111-8111-111111111111",
                WorkEmbeddingJobLease {
                    now_ms: 10,
                    lease_until_ms: 20,
                },
            )
            .await
            .unwrap();
        assert_eq!(fence.epoch, 1);
        store.ensure_work_receipt_schema().await.unwrap();
        store
            .validate_work_embedding_job_fence(&fence, 19)
            .await
            .unwrap();
        assert_eq!(
            store
                .admit_work_embedding_job(&scope, &declaration)
                .await
                .unwrap(),
            job
        );
    }
}
