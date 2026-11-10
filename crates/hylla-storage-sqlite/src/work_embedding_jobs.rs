use hylla_model::{ArtifactRef, ChangeSetError, NodeError};
use hylla_storage::{WorkEmbeddingDeclarationId, WorkEmbeddingJob, WorkEmbeddingJobState};
use hylla_storage::{
    WorkEmbeddingJobError, WorkEmbeddingJobFence, WorkEmbeddingJobLease,
    validate_work_embedding_now, validate_work_embedding_uuid,
};
use rusqlite::{OptionalExtension, TransactionBehavior};

use crate::{SqliteError, SqliteStorage};

pub(crate) fn ensure_schema(conn: &mut rusqlite::Connection) -> Result<(), SqliteError> {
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
    let columns = {
        let mut statement = tx.prepare("PRAGMA table_info(work_embedding_jobs)")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for (column, declaration) in [
        ("owner_uuid", "TEXT"),
        (
            "fence_epoch",
            "INTEGER NOT NULL DEFAULT 0 CHECK (fence_epoch >= 0)",
        ),
        ("lease_until_ms", "INTEGER"),
    ] {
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
            version_start INTEGER NOT NULL, content_fingerprint TEXT NOT NULL,
            UNIQUE(artifact_id,branch,declaration_id,node_id,facet,version_start,content_fingerprint)
        );"
    ))?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn admit_in_transaction(
    conn: &rusqlite::Connection,
    scope: &ArtifactRef,
    declaration: &WorkEmbeddingDeclarationId,
) -> Result<WorkEmbeddingJob, SqliteError> {
    let key = (
        scope.artifact_id.as_str(),
        scope.branch.as_str(),
        declaration.as_str(),
    );
    conn.execute(
        "INSERT INTO work_embedding_jobs (artifact_id,branch,declaration_id) VALUES (?,?,?)
         ON CONFLICT(artifact_id,branch,declaration_id) DO NOTHING",
        key,
    )?;
    let uuid = conn.query_row(
        "SELECT uuid FROM work_embedding_jobs WHERE artifact_id=? AND branch=? AND declaration_id=? AND state='pending'",
        key, |row| row.get(0),
    )?;
    Ok(WorkEmbeddingJob {
        uuid,
        state: WorkEmbeddingJobState::Pending,
    })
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
                self.storage.conn.begin_publication(work)?;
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

impl SqliteStorage {
    /// Publishes only the durable attempt under its current lease and captured admission.
    /// This does not establish freshness against a separate settings database.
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
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
                    || write.expected_version_start.value() < 0
                    || crate::apply::is_gdd_working_band(write.expected_version_start)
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
                // A rejected anchor is terminal for this declaration, but is not vector readiness.
                tx.execute(
                            "INSERT INTO work_embedding_coverage(result_uuid,artifact_id,branch,declaration_id,node_id,facet,version_start,content_fingerprint)
                             VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(artifact_id,branch,declaration_id,node_id,facet,version_start,content_fingerprint)
                             DO UPDATE SET result_uuid=excluded.result_uuid",
                            rusqlite::params![result.uuid, scope.artifact_id.as_str(), scope.branch.as_str(), declaration.as_str(),
                                write.node_id.as_str(), write.facet.as_str(), write.expected_version_start.value(),
                                write.expected_content_fingerprint.as_str()],
                        )?;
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
        self.conn.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            check_fence(&tx, &fence, now_ms)?;
            this.prevalidate_embedding_outcomes(&tx, &batch.writes)?;
            if batch.writes.iter().any(|write| {
                write.expected_version_start.value() < 0
                    || crate::apply::is_gdd_working_band(write.expected_version_start)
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
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                check_fence(&tx, &fence, now_ms)?;
                let result = read_result(&tx, &fence.job_uuid, &attempt_uuid)?;
                tx.commit()?;
                Ok(result)
            })
            .await
    }

    /// Pages identities only: replay need not hydrate every paid result before publishing one.
    /// The caller drains `next_cursor` and resolves each payload through publication.
    pub async fn accepted_work_embedding_attempts_page(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<String>, SqliteError> {
        self.require_work_embedding_schema()?;
        if let Some(after) = &after {
            validate_work_embedding_uuid(after.as_str())?;
        }
        let after = after.map(|cursor| cursor.to_string());
        let fence = fence.clone();
        self.conn
            .with_read(move |conn| {
                check_fence(conn, &fence, now_ms)?;
                let mut statement = conn.prepare(
                    "SELECT attempt_uuid FROM work_embedding_job_results
                 WHERE job_uuid=?1 AND state='accepted' AND (?2 IS NULL OR attempt_uuid>?2)
                 ORDER BY attempt_uuid LIMIT ?3",
                )?;
                let rows = statement.query_map(
                    rusqlite::params![fence.job_uuid, after, i64::from(limit.get()) + 1],
                    |row| row.get::<_, String>(0),
                )?;
                let mut items = rows.collect::<Result<Vec<_>, _>>()?;
                for attempt in &items {
                    validate_work_embedding_uuid(attempt)?;
                }
                if items.len() > limit.get() as usize {
                    items.pop();
                    let cursor =
                        hylla_model::Cursor::new(items.last().expect("nonzero page").clone());
                    Ok(hylla_model::Page::truncated(items, cursor))
                } else {
                    Ok(hylla_model::Page::complete(items))
                }
            })
            .await
    }

    /// Drains recoverable attempts without requiring the worker to remember their identities.
    pub async fn accepted_work_embedding_results(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<Vec<hylla_storage::WorkEmbeddingJobResult>, SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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

    /// Search readiness requires a published receipt for the current declaration and node anchor.
    /// No ownership token is needed for this read-only projection.
    pub async fn current_work_embedding_nodes(
        &self,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
    ) -> Result<std::collections::HashSet<hylla_model::NodeId>, SqliteError> {
        self.current_work_embedding_nodes_filtered(scope, declaration, None)
            .await
    }

    /// Exact-node readiness must not hydrate unrelated board content.
    pub async fn current_work_embedding_node(
        &self,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
        node: &hylla_model::NodeId,
    ) -> Result<bool, SqliteError> {
        Ok(self
            .current_work_embedding_nodes_filtered(scope, declaration, Some(node))
            .await?
            .contains(node))
    }

    async fn current_work_embedding_nodes_filtered(
        &self,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
        node: Option<&hylla_model::NodeId>,
    ) -> Result<std::collections::HashSet<hylla_model::NodeId>, SqliteError> {
        self.require_work_embedding_schema()?;
        let scope = scope.clone();
        let declaration = declaration.clone();
        let node = node.cloned();
        let payload_rows = std::sync::Arc::clone(&self.reader_payload_rows);
        let coverage_payload_rows = std::sync::Arc::clone(&self.reader_coverage_payload_rows);
        self.conn.with_read(move |conn| {
            let has_vectors: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='node_embeddings')",
                [], |row| row.get(0),
            )?;
            if !has_vectors { return Ok(std::collections::HashSet::new()); }
            let mut sql = String::from(
                "SELECT c.node_id, c.content_fingerprint, n.locator_json,
                    CAST(n.kind AS BLOB), CAST(n.name AS BLOB), CAST(n.content AS BLOB)
                 FROM work_embedding_coverage c
                 JOIN work_embedding_job_results r ON r.uuid=c.result_uuid AND r.state='published'
                 JOIN nodes n ON n.artifact_id=c.artifact_id AND n.branch=c.branch
                    AND n.node_id=c.node_id AND n.version_start=c.version_start
                    AND n.version_end IS NULL AND n.scope_kind='artifact'
                 WHERE c.artifact_id=?1 AND c.branch=?2 AND c.declaration_id=?3 AND c.facet='content'
                    AND n.embedding_rejected=0
                    AND EXISTS(SELECT 1 FROM node_embeddings e WHERE e.scope_kind='artifact'
                        AND e.artifact_id=c.artifact_id AND e.branch=c.branch AND e.node_id=c.node_id
                        AND e.facet='content' AND e.version_end IS NULL)",
            );
            let mut params = vec![
                scope.artifact_id.as_str(), scope.branch.as_str(), declaration.as_str()
            ];
            if let Some(node) = &node {
                sql.push_str(" AND c.node_id=?4");
                params.push(node.as_str());
            }
            let mut statement = conn.prepare(&sql)?;
            let mut rows = statement.query(rusqlite::params_from_iter(params))?;
            let mut covered = std::collections::HashSet::new();
            while let Some(row) = rows.next()? {
                crate::reads::count_payload(&payload_rows);
                crate::reads::count_payload(&coverage_payload_rows);
                let id: String = row.get(0)?;
                let fingerprint: String = row.get(1)?;
                let locator = row.get::<_, Option<String>>(2)?
                    .as_deref().map(serde_json::from_str::<hylla_model::Locator>).transpose()?;
                let kind = crate::text::blob_text(row, 3, "kind")?
                    .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".into()))?;
                let name = crate::text::blob_text(row, 4, "name")?
                    .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".into()))?;
                let content = crate::text::blob_text(row, 5, "content")?;
                if hylla_model::content_fingerprint(&kind, &name, content.as_deref(), locator.as_ref()).as_str() == fingerprint {
                    covered.insert(crate::reads::parse_node_id(&id)?);
                }
            }
            Ok(covered)
        }).await
    }

    /// A published receipt covers only the admitted declaration and the current node anchor.
    pub async fn work_embedding_coverage(
        &self,
        fence: &WorkEmbeddingJobFence,
        key: &hylla_storage::WorkEmbeddingCoverageKey,
        now_ms: i64,
    ) -> Result<bool, SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        let key = key.clone();
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                check_fence(&tx, &fence, now_ms)?;
                let covered: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM work_embedding_coverage c
                 JOIN work_embedding_jobs j ON j.artifact_id=c.artifact_id
                    AND j.branch=c.branch AND j.declaration_id=c.declaration_id
                 JOIN work_embedding_job_results r ON r.uuid=c.result_uuid AND r.job_uuid=j.uuid
                 WHERE j.uuid=?1 AND r.state='published' AND c.node_id=?2 AND c.facet=?3
                    AND c.version_start=?4 AND c.content_fingerprint=?5)",
                    rusqlite::params![
                        fence.job_uuid,
                        key.node_id.as_str(),
                        key.facet.as_str(),
                        key.version_start.value(),
                        key.content_fingerprint.as_str()
                    ],
                    |row| row.get(0),
                )?;
                let current = if covered {
                    let mut statement = tx.prepare(
                        "SELECT n.version_start, n.locator_json, CAST(n.kind AS BLOB),
                        CAST(n.name AS BLOB), CAST(n.content AS BLOB)
                     FROM nodes n JOIN work_embedding_jobs j
                        ON n.artifact_id=j.artifact_id AND n.branch=j.branch
                     WHERE j.uuid=?1 AND n.scope_kind='artifact' AND n.node_id=?2
                        AND n.version_end IS NULL",
                    )?;
                    let mut rows =
                        statement.query(rusqlite::params![fence.job_uuid, key.node_id.as_str()])?;
                    let matches = if let Some(row) = rows.next()? {
                        let version_start: i64 = row.get(0)?;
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
                        version_start == key.version_start.value()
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
    pub async fn release_work_embedding_job(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(SqliteError::WorkEmbeddingJobSchemaRequired);
        }
        Ok(())
    }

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
        self.conn.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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

    pub async fn renew_work_embedding_job(
        &self,
        fence: &WorkEmbeddingJobFence,
        lease: WorkEmbeddingJobLease,
    ) -> Result<WorkEmbeddingJobFence, SqliteError> {
        self.require_work_embedding_schema()?;
        lease.validate()?;
        let fence = fence.clone();
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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

    pub async fn validate_work_embedding_job_fence(
        &self,
        fence: &WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), SqliteError> {
        self.require_work_embedding_schema()?;
        let fence = fence.clone();
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
    pub async fn admit_work_embedding_job(
        &self,
        scope: &ArtifactRef,
        declaration: &WorkEmbeddingDeclarationId,
    ) -> Result<WorkEmbeddingJob, SqliteError> {
        scope.validate().map_err(|error| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(error)))
        })?;
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(SqliteError::WorkEmbeddingJobSchemaRequired);
        }
        let scope = scope.clone();
        let declaration = declaration.clone();
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let job = admit_in_transaction(&tx, &scope, &declaration)?;
                tx.commit()?;
                Ok(job)
            })
            .await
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
        let store = SqliteStorage::open_in_memory().await.unwrap();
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
                content: Some(
                    r#"{"uuid":"00000000-0000-4000-8000-000000000001","author":"builder","body":"real card content"}"#.into(),
                ),
                ..Default::default()
            },
            version: hylla_model::SnapshotWindow::open(
                hylla_model::Snapshot::committed(1).unwrap(),
            ),
            enrichment: None,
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
                expected_version_start: hylla_model::Snapshot::committed(1).unwrap(),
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
        let store = SqliteStorage::open_local(&path).await.unwrap();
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
        let store = SqliteStorage::open_local(&path).await.unwrap();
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
