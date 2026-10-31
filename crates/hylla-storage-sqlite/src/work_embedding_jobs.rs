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

impl SqliteStorage {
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

#[cfg(test)]
mod tests {
    use super::*;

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
