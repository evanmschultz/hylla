use hylla_model::{ArtifactRef, ChangeSetError, NodeError};
use hylla_storage::{WorkEmbeddingDeclarationId, WorkEmbeddingJob, WorkEmbeddingJobState};
use rusqlite::TransactionBehavior;

use crate::{SqliteError, SqliteStorage};

pub(crate) fn ensure_schema(conn: &mut rusqlite::Connection) -> Result<(), SqliteError> {
    conn.execute_batch(concat!(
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
    Ok(())
}

impl SqliteStorage {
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
        self.conn.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
