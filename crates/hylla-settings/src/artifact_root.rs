//! Where an artifact@branch lives on THIS machine.
//!
//! Path ids and locators are relative to the artifact root (DL-348 item 4), so
//! the corpus names no directory on any particular machine. Every surface that
//! touches the FILES — GDD above all — therefore needs the anchor those
//! relative paths resolve against, and settings.db is where machine-local state
//! belongs: putting it in the corpus would undo the portability the ruling
//! bought.
//!
//! Ingest is the writer, because ingest is the one moment the root is known as
//! a fact rather than a guess. A reader that finds no row REFUSES; there is no
//! inference from the trust table, where one trusted directory may hold many
//! artifacts and none of them is nameable from the artifact id.

use camino::{Utf8Path, Utf8PathBuf};

use crate::db::Value;
use crate::retry::{execute_with_lock_retry, query_first_row_with_lock_retry};
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

impl SettingsDb {
    /// Records `root` as the checkout `(artifact_id, branch)` was ingested from,
    /// replacing any earlier row for that pair.
    ///
    /// # Errors
    /// [`SettingsError::RelativeArtifactRoot`] when `root` is relative;
    /// timestamp or driver failures otherwise.
    pub async fn artifact_root_set(
        &self,
        artifact_id: &str,
        branch: &str,
        root: &Utf8Path,
    ) -> Result<(), SettingsError> {
        if !root.is_absolute() {
            return Err(SettingsError::RelativeArtifactRoot {
                root: root.to_string(),
            });
        }
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(artifact_id.to_string()),
            Value::Text(branch.to_string()),
            Value::Text(root.to_string()),
            Value::Text(util::now_rfc3339()?),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO artifact_roots (artifact_id, branch, root, recorded_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(artifact_id, branch)
                     DO UPDATE SET root = excluded.root, recorded_at = excluded.recorded_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// The recorded checkout for `(artifact_id, branch)`, or `None` when the
    /// pair was never ingested on this machine.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored root that is relative — this
    /// crate is the sole writer and refuses one, so a relative row on disk is
    /// corruption, never a value to resolve against `cwd`. Driver failures
    /// otherwise.
    pub async fn artifact_root_get(
        &self,
        artifact_id: &str,
        branch: &str,
    ) -> Result<Option<Utf8PathBuf>, SettingsError> {
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(artifact_id.to_string()),
            Value::Text(branch.to_string()),
        ];
        let row = query_first_row_with_lock_retry(
            || {
                self.conn().query(
                    "SELECT root FROM artifact_roots WHERE artifact_id = ?1 AND branch = ?2",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let root: String = row.get(0).seal()?;
        let root = Utf8PathBuf::from(root);
        if !root.is_absolute() {
            return Err(SettingsError::CorruptRow(format!(
                "artifact_roots row for ({artifact_id}, {branch}) holds relative root {root:?}"
            )));
        }
        Ok(Some(root))
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8Path;

    use crate::SettingsDb;
    use crate::error::SettingsError;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory()
            .await
            .expect("open settings.db")
    }

    #[tokio::test]
    async fn absent_pair_reads_none() {
        let db = db().await;
        assert_eq!(
            db.artifact_root_get("a", "main").await.expect("get"),
            None,
            "an artifact never ingested here must read absent, never a guess"
        );
    }

    #[tokio::test]
    async fn set_then_get_round_trips_per_branch() {
        let db = db().await;
        db.artifact_root_set("a", "main", Utf8Path::new("/tmp/checkout-main"))
            .await
            .expect("set main");
        db.artifact_root_set("a", "draft", Utf8Path::new("/tmp/checkout-draft"))
            .await
            .expect("set draft");
        assert_eq!(
            db.artifact_root_get("a", "main").await.expect("get main"),
            Some(Utf8Path::new("/tmp/checkout-main").to_owned())
        );
        assert_eq!(
            db.artifact_root_get("a", "draft").await.expect("get draft"),
            Some(Utf8Path::new("/tmp/checkout-draft").to_owned())
        );
    }

    #[tokio::test]
    async fn a_re_ingest_elsewhere_replaces_the_row() {
        let db = db().await;
        db.artifact_root_set("a", "main", Utf8Path::new("/tmp/one"))
            .await
            .expect("set");
        db.artifact_root_set("a", "main", Utf8Path::new("/tmp/two"))
            .await
            .expect("re-set");
        assert_eq!(
            db.artifact_root_get("a", "main").await.expect("get"),
            Some(Utf8Path::new("/tmp/two").to_owned())
        );
    }

    #[tokio::test]
    async fn a_relative_root_is_refused() {
        let db = db().await;
        let err = db
            .artifact_root_set("a", "main", Utf8Path::new("checkout"))
            .await
            .expect_err("a relative root must not store");
        assert!(
            matches!(err, SettingsError::RelativeArtifactRoot { .. }),
            "expected RelativeArtifactRoot, got {err:?}"
        );
        assert_eq!(db.artifact_root_get("a", "main").await.expect("get"), None);
    }
}
