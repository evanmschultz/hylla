//! Pending trust requests: the paths a GDD leg refused for want of a trust
//! decision, left for the owner to answer in the app.
//!
//! A Hylla-spawned agent runs headless and can never grant itself trust, so a
//! refusal alone would strand it. The refusing process records the path in
//! `trust_requests`; the app, which shares this `settings.db`, asks the owner.
//! A decision is still made only through [`SettingsDb::trust_set`] — a request
//! grants nothing.

use camino::{Utf8Path, Utf8PathBuf};
use time::OffsetDateTime;

use crate::db::{Row, Value};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::trust::normalize_abs_gated;
use crate::{SealDriverError, SettingsDb, SettingsError, TrustDecision, TrustKind, util};

/// One pending request: a path no stored decision covers yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustRequest {
    /// The row's uuid (DL-321).
    pub uuid: String,
    /// Canonical-absolute path the owner is asked to trust.
    pub path: Utf8PathBuf,
    /// Directory vs repo, for the prompt's badge.
    pub kind: TrustKind,
    /// When it was last asked for.
    pub requested_at: OffsetDateTime,
}

fn row_to_request(row: &Row) -> Result<TrustRequest, SettingsError> {
    let path: String = row.get(0).seal()?;
    let kind: String = row.get(1).seal()?;
    let requested_at: String = row.get(2).seal()?;
    Ok(TrustRequest {
        uuid: row.get(3).seal()?,
        path: Utf8PathBuf::from(path),
        kind: TrustKind::from_stored(&kind)?,
        requested_at: util::parse_rfc3339(&requested_at)?,
    })
}

impl SettingsDb {
    /// Records that `path` needs a trust decision. Asking again for the same
    /// path refreshes its time and keeps its row and uuid.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] / [`SettingsError::TrustPathTooBroad`]
    /// for a path no decision could be stored for; driver failures otherwise.
    pub async fn trust_request_record(
        &self,
        path: impl AsRef<Utf8Path>,
        kind: TrustKind,
    ) -> Result<(), SettingsError> {
        let canonical = normalize_abs_gated(path.as_ref())?;
        let params = vec![
            Value::Text(canonical.into_string()),
            Value::Text(kind.as_str().to_owned()),
            Value::Text(util::now_rfc3339()?),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO trust_requests (path, kind, requested_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(path) DO UPDATE SET
                        kind = excluded.kind, requested_at = excluded.requested_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// The requests still waiting, ordered by path: a request whose path a
    /// stored decision now covers — granted or denied from anywhere, the app,
    /// the CLI, another host — is not listed.
    ///
    /// # Errors
    /// A malformed row ([`SettingsError::CorruptRow`]) or driver failures.
    pub async fn trust_requests_pending(&self) -> Result<Vec<TrustRequest>, SettingsError> {
        let all = util::list_drained(
            self.conn(),
            "SELECT path, kind, requested_at, uuid FROM trust_requests ORDER BY path",
            None,
            row_to_request,
        )
        .await?
        .items;
        let mut out = Vec::with_capacity(all.len());
        for request in all {
            if self.trust_check(&request.path).await? == TrustDecision::Unknown {
                out.push(request);
            }
        }
        Ok(out)
    }

    /// Drops the request for `path`; `true` when one was recorded.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] / [`SettingsError::TrustPathTooBroad`];
    /// driver failures otherwise.
    pub async fn trust_request_clear(
        &self,
        path: impl AsRef<Utf8Path>,
    ) -> Result<bool, SettingsError> {
        let canonical = normalize_abs_gated(path.as_ref())?;
        let params = vec![Value::Text(canonical.into_string())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM trust_requests WHERE path = ?1 RETURNING path",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open settings")
    }

    #[tokio::test]
    async fn a_recorded_request_is_pending_once_with_its_canonical_path() {
        let db = db().await;
        db.trust_request_record("/w/./repo", TrustKind::Dir)
            .await
            .unwrap();
        let first = db.trust_requests_pending().await.unwrap();
        db.trust_request_record("/w/repo", TrustKind::Repo)
            .await
            .unwrap();
        let pending = db.trust_requests_pending().await.unwrap();
        assert_eq!(pending.len(), 1, "one row per path: {pending:?}");
        assert_eq!(pending[0].path, Utf8PathBuf::from("/w/repo"));
        assert_eq!(pending[0].kind, TrustKind::Repo);
        assert_eq!(pending[0].uuid, first[0].uuid, "asking again keeps the row");
        assert_eq!(pending[0].uuid.len(), 36, "a v4 uuid");
    }

    #[tokio::test]
    async fn every_request_row_carries_its_own_uuid() {
        let db = db().await;
        for p in ["/w/a", "/w/b"] {
            db.trust_request_record(p, TrustKind::Repo).await.unwrap();
        }
        let pending = db.trust_requests_pending().await.unwrap();
        assert_eq!(pending.len(), 2);
        assert!(pending[0].uuid != pending[1].uuid, "{pending:?}");
    }

    #[tokio::test]
    async fn a_decision_from_anywhere_stops_the_request_being_pending() {
        let db = db().await;
        db.trust_request_record("/w/a/src/lib.rs", TrustKind::Repo)
            .await
            .unwrap();
        db.trust_request_record("/w/b", TrustKind::Dir)
            .await
            .unwrap();
        db.trust_set("/w/a", TrustKind::Repo, TrustDecision::Trusted)
            .await
            .unwrap();
        db.trust_set("/w/b", TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(db.trust_requests_pending().await.unwrap(), Vec::new());
    }

    #[tokio::test]
    async fn a_revoked_decision_makes_the_request_pending_again() {
        let db = db().await;
        db.trust_request_record("/w/b", TrustKind::Dir)
            .await
            .unwrap();
        db.trust_set("/w/b", TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();
        assert!(db.trust_requests_pending().await.unwrap().is_empty());
        assert!(db.trust_revoke("/w/b").await.unwrap());
        let pending: Vec<_> = db
            .trust_requests_pending()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(pending, vec![Utf8PathBuf::from("/w/b")]);
    }

    #[tokio::test]
    async fn clearing_removes_only_that_request() {
        let db = db().await;
        db.trust_request_record("/w/a", TrustKind::Repo)
            .await
            .unwrap();
        db.trust_request_record("/w/b", TrustKind::Repo)
            .await
            .unwrap();
        assert!(db.trust_request_clear("/w/a").await.unwrap());
        assert!(!db.trust_request_clear("/w/a").await.unwrap());
        let pending: Vec<_> = db
            .trust_requests_pending()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(pending, vec![Utf8PathBuf::from("/w/b")]);
    }

    #[tokio::test]
    async fn a_request_grants_nothing() {
        let db = db().await;
        db.trust_request_record("/w/a", TrustKind::Repo)
            .await
            .unwrap();
        assert_eq!(
            db.trust_check("/w/a").await.unwrap(),
            TrustDecision::Unknown
        );
    }

    #[tokio::test]
    async fn relative_and_root_paths_are_refused() {
        let db = db().await;
        assert!(matches!(
            db.trust_request_record("rel", TrustKind::Repo).await,
            Err(SettingsError::RelativeTrustPath { .. })
        ));
        assert!(matches!(
            db.trust_request_record("/", TrustKind::Repo).await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
    }
}
