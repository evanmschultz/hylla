//! The `file_trust` repo: the owner's answer to "do you trust this file?",
//! asked before Hylla opens a file to show it.
//!
//! A file can carry content that attacks the program that opens it, so no
//! viewer is handed a file's bytes until the owner said yes to that file. The
//! answer is made only by a person in the app; attaching a file, by a person
//! or an agent, grants nothing.
//!
//! The unit of trust is ONE FILE: its canonical-absolute path together with
//! the SHA-256 of its content. A decision for a path whose content has since
//! changed answers [`FileTrust::Changed`], never the old decision, so new
//! content is always asked about. [`SettingsDb::file_trust_check`] and
//! [`SettingsDb::file_trust_set`] are the whole of that unit: widening it to a
//! folder or a project changes those two and nothing that calls them.
//!
//! This table is separate from `trusted_paths` on purpose. A row there lets an
//! agent EDIT under a folder; a row here lets the owner VIEW one file. Neither
//! implies the other.

use camino::{Utf8Path, Utf8PathBuf};
use libsql::Value;
use time::OffsetDateTime;

use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::trust::normalize_abs_gated;
use crate::{SealDriverError, SettingsDb, SettingsError, TrustDecision, util};

/// What the stored decisions say about one file as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileTrust {
    /// The owner trusted this path with this content.
    Trusted,
    /// The owner refused this path with this content.
    Denied,
    /// The owner decided on this path when its content was different. The old
    /// answer does not carry over, whichever it was.
    Changed,
    /// The owner has not been asked about this path.
    Unknown,
}

/// One `file_trust` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDecision {
    /// The row's uuid (DL-321).
    pub uuid: String,
    /// Canonical-absolute path of the file.
    pub path: Utf8PathBuf,
    /// Lowercase hex SHA-256 of the content the decision was made about.
    pub sha256: String,
    /// `Trusted` or `Denied`; never `Unknown`.
    pub decision: TrustDecision,
    /// When the decision was recorded (UTC).
    pub decided_at: OffsetDateTime,
}

fn stored_token(decision: TrustDecision, path: &Utf8Path) -> Result<&'static str, SettingsError> {
    match decision {
        TrustDecision::Trusted => Ok("trusted"),
        TrustDecision::Denied => Ok("denied"),
        TrustDecision::Unknown => Err(SettingsError::UnknownTrustDecision {
            path: path.to_string(),
        }),
    }
}

fn from_token(token: &str) -> Result<TrustDecision, SettingsError> {
    match token {
        "trusted" => Ok(TrustDecision::Trusted),
        "denied" => Ok(TrustDecision::Denied),
        other => Err(SettingsError::CorruptRow(format!(
            "file_trust.decision has unknown value {other:?}"
        ))),
    }
}

/// A content hash is what tells one version of a file from the next, so a
/// value that is not one would make every later check read `Changed` or,
/// worse, match by accident.
fn checked_sha256(sha256: &str) -> Result<&str, SettingsError> {
    let hex = sha256.len() == 64
        && sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if hex {
        Ok(sha256)
    } else {
        Err(SettingsError::CorruptRow(format!(
            "a file's content hash must be 64 lowercase hex characters, got {sha256:?}"
        )))
    }
}

fn row_to_decision(row: &libsql::Row) -> Result<FileDecision, SettingsError> {
    let path: String = row.get(0).seal()?;
    let decision: String = row.get(2).seal()?;
    let decided_at: String = row.get(3).seal()?;
    Ok(FileDecision {
        path: Utf8PathBuf::from(path),
        sha256: row.get(1).seal()?,
        decision: from_token(&decision)?,
        decided_at: util::parse_rfc3339(&decided_at)?,
        uuid: row.get(4).seal()?,
    })
}

impl SettingsDb {
    /// Whether the owner trusts the file at `path` whose content hashes to
    /// `sha256`. The path is matched exactly, so a decision about one file
    /// never covers another, and a case variant of a trusted path is a
    /// different file until the owner says otherwise.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] / [`SettingsError::TrustPathTooBroad`]
    /// for a path that names no file; a malformed hash or row; driver failures.
    pub async fn file_trust_check(
        &self,
        path: impl AsRef<Utf8Path>,
        sha256: &str,
    ) -> Result<FileTrust, SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let sha256 = checked_sha256(sha256)?;
        let mut rows = self
            .conn()
            .query(
                "SELECT path, sha256, decision, decided_at, uuid FROM file_trust WHERE path = ?1",
                [canon.as_str()],
            )
            .await
            .seal()?;
        let Some(row) = rows.next().await.seal()? else {
            return Ok(FileTrust::Unknown);
        };
        let stored = row_to_decision(&row)?;
        if stored.sha256 != sha256 {
            return Ok(FileTrust::Changed);
        }
        Ok(match stored.decision {
            TrustDecision::Trusted => FileTrust::Trusted,
            TrustDecision::Denied => FileTrust::Denied,
            // Never stored: `from_token` reads two tokens only.
            TrustDecision::Unknown => FileTrust::Unknown,
        })
    }

    /// Records the owner's `decision` about the file at `path` with content
    /// `sha256`, replacing any earlier decision for that path.
    ///
    /// # Errors
    /// As [`file_trust_check`](Self::file_trust_check), plus
    /// [`SettingsError::UnknownTrustDecision`] for `Unknown`, which is an
    /// absence and cannot be stored.
    pub async fn file_trust_set(
        &self,
        path: impl AsRef<Utf8Path>,
        sha256: &str,
        decision: TrustDecision,
    ) -> Result<(), SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let token = stored_token(decision, &canon)?;
        let params = vec![
            Value::Text(canon.into_string()),
            Value::Text(checked_sha256(sha256)?.to_owned()),
            Value::Text(token.to_owned()),
            Value::Text(util::now_rfc3339()?),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO file_trust (path, sha256, decision, decided_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(path) DO UPDATE SET
                        sha256 = excluded.sha256, decision = excluded.decision,
                        decided_at = excluded.decided_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Every file decision, ordered by path, fully drained.
    ///
    /// # Errors
    /// A malformed row or driver failures.
    pub async fn file_trust_list(&self) -> Result<Vec<FileDecision>, SettingsError> {
        Ok(util::list_drained(
            self.conn(),
            "SELECT path, sha256, decision, decided_at, uuid FROM file_trust ORDER BY path",
            None,
            row_to_decision,
        )
        .await?
        .items)
    }

    /// Removes the decision for exactly `path`; `true` when one existed. The
    /// file is back to not asked about, so the next open asks.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] / [`SettingsError::TrustPathTooBroad`];
    /// driver failures otherwise.
    pub async fn file_trust_revoke(
        &self,
        path: impl AsRef<Utf8Path>,
    ) -> Result<bool, SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let params = vec![Value::Text(canon.into_string())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM file_trust WHERE path = ?1 RETURNING path",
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
    use crate::TrustKind;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open settings")
    }

    #[tokio::test]
    async fn a_file_nobody_was_asked_about_is_unknown() {
        let db = db().await;
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", A).await.unwrap(),
            FileTrust::Unknown
        );
        assert!(db.file_trust_list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_decision_holds_for_that_path_and_that_content_only() {
        let db = db().await;
        db.file_trust_set("/w/./paper.pdf", A, TrustDecision::Trusted)
            .await
            .unwrap();
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", A).await.unwrap(),
            FileTrust::Trusted
        );
        // New content at the same path is asked about again.
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", B).await.unwrap(),
            FileTrust::Changed
        );
        // Neither a sibling, the folder, a file below a like-named folder, nor
        // a case variant is covered.
        for other in ["/w/other.pdf", "/w", "/w/paper.pdf/x", "/w/Paper.pdf"] {
            assert_eq!(
                db.file_trust_check(other, A).await.unwrap(),
                FileTrust::Unknown,
                "{other}"
            );
        }
    }

    #[tokio::test]
    async fn a_denial_is_kept_and_a_changed_file_drops_it_too() {
        let db = db().await;
        db.file_trust_set("/w/paper.pdf", A, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", A).await.unwrap(),
            FileTrust::Denied
        );
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", B).await.unwrap(),
            FileTrust::Changed
        );
    }

    #[tokio::test]
    async fn a_new_answer_replaces_the_old_one_and_keeps_the_row() {
        let db = db().await;
        db.file_trust_set("/w/paper.pdf", A, TrustDecision::Denied)
            .await
            .unwrap();
        let first = db.file_trust_list().await.unwrap();
        db.file_trust_set("/w/paper.pdf", B, TrustDecision::Trusted)
            .await
            .unwrap();
        let rows = db.file_trust_list().await.unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].path, Utf8PathBuf::from("/w/paper.pdf"));
        assert_eq!(rows[0].sha256, B);
        assert_eq!(rows[0].decision, TrustDecision::Trusted);
        assert_eq!(rows[0].uuid, first[0].uuid);
        assert_eq!(rows[0].uuid.len(), 36, "a v4 uuid");
        // The old content is no longer what was trusted.
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", A).await.unwrap(),
            FileTrust::Changed
        );
    }

    #[tokio::test]
    async fn revoking_puts_the_file_back_to_not_asked() {
        let db = db().await;
        db.file_trust_set("/w/a.pdf", A, TrustDecision::Trusted)
            .await
            .unwrap();
        db.file_trust_set("/w/b.pdf", B, TrustDecision::Denied)
            .await
            .unwrap();
        assert!(db.file_trust_revoke("/w/a.pdf").await.unwrap());
        assert!(!db.file_trust_revoke("/w/a.pdf").await.unwrap());
        assert_eq!(
            db.file_trust_check("/w/a.pdf", A).await.unwrap(),
            FileTrust::Unknown
        );
        assert_eq!(
            db.file_trust_check("/w/b.pdf", B).await.unwrap(),
            FileTrust::Denied
        );
    }

    /// Viewing a file and letting an agent edit a folder are separate grants.
    #[tokio::test]
    async fn folder_trust_and_file_trust_never_stand_in_for_each_other() {
        let db = db().await;
        db.trust_set("/w", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        assert_eq!(
            db.file_trust_check("/w/paper.pdf", A).await.unwrap(),
            FileTrust::Unknown
        );
        db.file_trust_set("/v/paper.pdf", A, TrustDecision::Trusted)
            .await
            .unwrap();
        assert_eq!(
            db.trust_check("/v/paper.pdf").await.unwrap(),
            TrustDecision::Unknown
        );
    }

    #[tokio::test]
    async fn nothing_that_is_not_a_decision_about_a_file_is_stored() {
        let db = db().await;
        assert!(matches!(
            db.file_trust_set("/w/a.pdf", A, TrustDecision::Unknown)
                .await,
            Err(SettingsError::UnknownTrustDecision { .. })
        ));
        assert!(matches!(
            db.file_trust_set("rel.pdf", A, TrustDecision::Trusted)
                .await,
            Err(SettingsError::RelativeTrustPath { .. })
        ));
        assert!(matches!(
            db.file_trust_set("/", A, TrustDecision::Trusted).await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
        for bad in ["", "abc", &A.to_uppercase(), &format!("{A}0")] {
            assert!(
                matches!(
                    db.file_trust_set("/w/a.pdf", bad, TrustDecision::Trusted)
                        .await,
                    Err(SettingsError::CorruptRow(_))
                ),
                "{bad:?}"
            );
            assert!(db.file_trust_check("/w/a.pdf", bad).await.is_err());
        }
        assert!(db.file_trust_list().await.unwrap().is_empty());
        // The table refuses what the repo would never write.
        let raw = "INSERT INTO file_trust (path, sha256, decision, decided_at) \
                   VALUES ('/w/a.pdf', ?1, ?2, '2026-01-01T00:00:00Z')";
        assert!(db.conn().execute(raw, [A, "maybe"]).await.is_err());
        assert!(db.conn().execute(raw, ["short", "trusted"]).await.is_err());
    }
}
