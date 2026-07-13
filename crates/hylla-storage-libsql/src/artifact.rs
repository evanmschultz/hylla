//! Artifact bookkeeping CRUD — the `artifacts` table.
//!
//! Mirrors [`hylla_storage::Storage`]'s `upsert_artifact`/`get_artifact`/
//! `delete_artifact`/`list_artifacts` quartet. `get_artifact` returns the
//! typed [`LibsqlError::ArtifactNotFound`] rather than a zero-value
//! `ArtifactMeta` — the exact ambiguity the Go MVP's `ArtifactRef` module doc
//! calls out as a repeated bug source (see `hylla_model::artifact` doc
//! comment).

use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage::ArtifactMeta;

use crate::{LibsqlError, LibsqlStorage};

impl LibsqlStorage {
    /// Inserts or updates the bookkeeping row for `r`. An existing row (same
    /// `(artifact_id, branch)`) is overwritten in place — this is
    /// bookkeeping metadata, not versioned graph content, so it has no
    /// window-closing history of its own (real history for a re-ingest
    /// lives in the `nodes`/`edges` rows [`crate::apply`] writes).
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] on a libsql driver failure.
    pub async fn upsert_artifact(
        &self,
        r: &ArtifactRef,
        m: &ArtifactMeta,
    ) -> Result<(), LibsqlError> {
        self.conn
            .execute(
                "INSERT INTO artifacts (artifact_id, branch, display_name, latest_version)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(artifact_id, branch) DO UPDATE SET
                     display_name = excluded.display_name,
                     latest_version = excluded.latest_version",
                (
                    r.artifact_id.as_str(),
                    r.branch.as_str(),
                    m.display_name.as_str(),
                    m.latest_version.value(),
                ),
            )
            .await?;
        Ok(())
    }

    /// Reads the bookkeeping row for `r`.
    ///
    /// # Errors
    /// Returns [`LibsqlError::ArtifactNotFound`] if no row exists for `r` —
    /// never a silently-returned zero-value `ArtifactMeta` (identity-triple
    /// round-trip contract).
    pub async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, LibsqlError> {
        let mut rows = self
            .conn
            .query(
                "SELECT display_name, latest_version FROM artifacts WHERE artifact_id = ?1 AND branch = ?2",
                (r.artifact_id.as_str(), r.branch.as_str()),
            )
            .await?;

        match rows.next().await? {
            Some(row) => {
                let display_name: String = row.get(0)?;
                let latest_version: i64 = row.get(1)?;
                Ok(ArtifactMeta {
                    display_name,
                    latest_version: Snapshot::new(latest_version),
                })
            }
            None => Err(LibsqlError::ArtifactNotFound(r.clone())),
        }
    }

    /// Deletes the bookkeeping row for `r`, if any. Idempotent — deleting a
    /// key that was never inserted (or already deleted) is not an error,
    /// matching ordinary SQL `DELETE` semantics; this method only removes
    /// the bookkeeping row, never the graph content under `r` (that is
    /// evicted via `ChangeSet::evict_file_paths` through [`crate::apply`]).
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] on a libsql driver failure.
    pub async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), LibsqlError> {
        self.conn
            .execute(
                "DELETE FROM artifacts WHERE artifact_id = ?1 AND branch = ?2",
                (r.artifact_id.as_str(), r.branch.as_str()),
            )
            .await?;
        Ok(())
    }

    /// Lists every tracked artifact with its metadata in one call.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] on a libsql driver failure, or
    /// [`LibsqlError::CorruptRow`] if a stored `(artifact_id, branch)` pair
    /// can no longer construct a valid [`ArtifactRef`] (both fields are
    /// `NOT NULL` at the schema level, so this only fires if the row was
    /// written by something other than `upsert_artifact`).
    pub async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, LibsqlError> {
        let mut rows = self
            .conn
            .query(
                "SELECT artifact_id, branch, display_name, latest_version FROM artifacts",
                (),
            )
            .await?;

        let mut out = Vec::new();
        while let Some(row) = rows.next().await? {
            let artifact_id: String = row.get(0)?;
            let branch: String = row.get(1)?;
            let display_name: String = row.get(2)?;
            let latest_version: i64 = row.get(3)?;

            let r = ArtifactRef::new(artifact_id, branch)
                .map_err(|e| LibsqlError::CorruptRow(e.to_string()))?;
            out.push((
                r,
                ArtifactMeta {
                    display_name,
                    latest_version: Snapshot::new(latest_version),
                },
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn meta(name: &str, version: i64) -> ArtifactMeta {
        ArtifactMeta {
            display_name: name.to_string(),
            latest_version: Snapshot::new(version),
        }
    }

    #[tokio::test]
    async fn get_artifact_on_missing_row_returns_typed_not_found() {
        let storage = store().await;
        let err = storage.get_artifact(&artifact()).await.unwrap_err();
        assert!(matches!(err, LibsqlError::ArtifactNotFound(r) if r == artifact()));
    }

    #[tokio::test]
    async fn upsert_then_get_round_trips() {
        let storage = store().await;
        storage
            .upsert_artifact(&artifact(), &meta("foo", 3))
            .await
            .expect("upsert");

        let got = storage.get_artifact(&artifact()).await.expect("get");
        assert_eq!(got, meta("foo", 3));
    }

    #[tokio::test]
    async fn upsert_twice_overwrites_in_place() {
        let storage = store().await;
        storage
            .upsert_artifact(&artifact(), &meta("foo", 1))
            .await
            .unwrap();
        storage
            .upsert_artifact(&artifact(), &meta("foo-renamed", 2))
            .await
            .unwrap();

        let got = storage.get_artifact(&artifact()).await.unwrap();
        assert_eq!(got, meta("foo-renamed", 2));

        // Only one row survives — this table is bookkeeping, not history.
        let all = storage.list_artifacts().await.unwrap();
        assert_eq!(all.len(), 1);
    }

    #[tokio::test]
    async fn delete_artifact_is_idempotent() {
        let storage = store().await;
        storage
            .delete_artifact(&artifact())
            .await
            .expect("delete missing is ok");

        storage
            .upsert_artifact(&artifact(), &meta("foo", 1))
            .await
            .unwrap();
        storage
            .delete_artifact(&artifact())
            .await
            .expect("delete existing");
        assert!(storage.get_artifact(&artifact()).await.is_err());

        // Deleting again is still not an error.
        storage
            .delete_artifact(&artifact())
            .await
            .expect("delete again");
    }

    #[tokio::test]
    async fn list_artifacts_returns_every_tracked_artifact() {
        let storage = store().await;
        let a = ArtifactRef::new("github.com/me/a", "main").unwrap();
        let b = ArtifactRef::new("github.com/me/b", "main").unwrap();
        storage.upsert_artifact(&a, &meta("a", 1)).await.unwrap();
        storage.upsert_artifact(&b, &meta("b", 1)).await.unwrap();

        let mut all = storage.list_artifacts().await.unwrap();
        all.sort_by(|x, y| x.0.artifact_id.cmp(&y.0.artifact_id));
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, a);
        assert_eq!(all[1].0, b);
    }
}
