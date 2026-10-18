//! Whether Hylla may open a file to show it: the VS Code model (DL-428,
//! DL-459, DL-677 item 3).
//!
//! A file can carry content that attacks the program that opens it, so no
//! viewer is handed a file's bytes until the owner trusts it. The thing
//! trusted is the FOLDER a file lives in, through the one trusted-folders list
//! (`trusted_paths`) that every surface reads: a file inside a trusted folder
//! opens with no question, and a file outside every trusted folder is asked
//! about once for its folder ([`SettingsDb::file_trust_grant_folder`]).
//!
//! The `file_trust` table keeps the narrower, per-file answers a folder
//! cannot give: a remembered "Don't open" (DL-428 item 2), and the trust a
//! person gives a file by attaching it themselves (DL-534 item 1), which must
//! not widen to the whole folder it came from. A per-file answer is about one
//! path with one content hash; new content at that path drops it. A folder
//! marked "don't trust" beats any per-file "trusted" except the person's own
//! attach (DL-680 item 2). [`SettingsDb::file_open_trust`] is the one rule
//! that combines them.
//!
//! An answer is made only by a person in the app; an agent's attach grants
//! nothing.

use camino::{Utf8Path, Utf8PathBuf};
use time::OffsetDateTime;

use crate::db::{Row, Value};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::trust::normalize_abs_gated;
use crate::{SealDriverError, SettingsDb, SettingsError, TrustDecision, TrustKind, util};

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

fn row_to_decision(row: &Row) -> Result<FileDecision, SettingsError> {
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
        let Some(row) = rows.next() else {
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
        self.write_file_decision(path.as_ref(), sha256, decision, false)
            .await
    }

    /// Records that the person attached the file at `path` with content
    /// `sha256` themselves (DL-534 item 1): it opens wherever it lives, even
    /// under a folder marked "don't trust" (DL-680 item 2), and that trust
    /// never widens to its folder. Replaces any earlier decision for that path.
    ///
    /// THIS IS THE PERSON'S OWN ACT. Only a surface a person attaches on may
    /// call it; an agent's attach records nothing.
    ///
    /// # Errors
    /// As [`file_trust_set`](Self::file_trust_set).
    pub async fn file_trust_own_attach(
        &self,
        path: impl AsRef<Utf8Path>,
        sha256: &str,
    ) -> Result<(), SettingsError> {
        self.write_file_decision(path.as_ref(), sha256, TrustDecision::Trusted, true)
            .await
    }

    async fn write_file_decision(
        &self,
        path: &Utf8Path,
        sha256: &str,
        decision: TrustDecision,
        own_attach: bool,
    ) -> Result<(), SettingsError> {
        let canon = normalize_abs_gated(path)?;
        let token = stored_token(decision, &canon)?;
        let params = vec![
            Value::Text(canon.into_string()),
            Value::Text(checked_sha256(sha256)?.to_owned()),
            Value::Text(token.to_owned()),
            Value::Text(util::now_rfc3339()?),
            Value::Integer(i64::from(own_attach)),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO file_trust (path, sha256, decision, decided_at, own_attach)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(path) DO UPDATE SET
                        sha256 = excluded.sha256, decision = excluded.decision,
                        decided_at = excluded.decided_at, own_attach = excluded.own_attach",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Whether the per-file row for `path` with content `sha256` is the
    /// person's own attach; `false` when there is no such row.
    async fn is_own_attach(&self, path: &Utf8Path, sha256: &str) -> Result<bool, SettingsError> {
        let canon = normalize_abs_gated(path)?;
        let mut rows = self
            .conn()
            .query(
                "SELECT own_attach FROM file_trust
                 WHERE path = ?1 AND sha256 = ?2 AND decision = 'trusted'",
                [canon.as_str(), checked_sha256(sha256)?],
            )
            .await
            .seal()?;
        let Some(row) = rows.next() else {
            return Ok(false);
        };
        let own: i64 = row.get(0).seal()?;
        Ok(own == 1)
    }

    /// Whether the owner trusts the file at `path` with content `sha256` to be
    /// opened, in this order:
    /// 1. A remembered "Don't open" about these bytes holds, even inside a
    ///    trusted folder (DL-428 item 2).
    /// 2. A file the person attached themselves opens wherever it lives
    ///    (DL-534 item 1, DL-680 item 2).
    /// 3. The deepest trusted-folders row above the file decides, so a folder
    ///    marked "don't trust" beats an older per-file "trusted" answer
    ///    (DL-680 item 2).
    /// 4. With no folder row, that older per-file "trusted" answer holds.
    ///
    /// With none of these, [`FileTrust::Changed`] when the file was decided on
    /// with other content, else [`FileTrust::Unknown`].
    ///
    /// # Errors
    /// As [`file_trust_check`](Self::file_trust_check) and
    /// [`trust_check`](Self::trust_check).
    pub async fn file_open_trust(
        &self,
        path: impl AsRef<Utf8Path>,
        sha256: &str,
    ) -> Result<FileTrust, SettingsError> {
        let path = path.as_ref();
        let own = self.file_trust_check(path, sha256).await?;
        if own == FileTrust::Denied {
            return Ok(own);
        }
        if own == FileTrust::Trusted && self.is_own_attach(path, sha256).await? {
            return Ok(own);
        }
        Ok(match self.trust_check(path).await? {
            TrustDecision::Trusted => FileTrust::Trusted,
            TrustDecision::Denied => FileTrust::Denied,
            TrustDecision::Unknown => own,
        })
    }

    /// The folder a "trust" answer about the file at `path` covers: the
    /// folder the file lives in (DL-428 item 1).
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`], or
    /// [`SettingsError::TrustPathTooBroad`] for a file whose folder is the
    /// filesystem root, which no answer may trust whole.
    pub fn file_trust_folder(path: impl AsRef<Utf8Path>) -> Result<Utf8PathBuf, SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let folder = canon.parent().map(Utf8Path::to_path_buf).ok_or_else(|| {
            SettingsError::TrustPathTooBroad {
                path: canon.to_string(),
            }
        })?;
        normalize_abs_gated(&folder)
    }

    /// The owner trusts the folder the file at `path` lives in, so it and
    /// every file under it open from now on; a "Don't open" kept for this one
    /// file is dropped, since the owner has just said the opposite. Returns
    /// the folder trusted.
    ///
    /// # Errors
    /// As [`file_trust_folder`](Self::file_trust_folder), plus driver
    /// failures.
    pub async fn file_trust_grant_folder(
        &self,
        path: impl AsRef<Utf8Path>,
    ) -> Result<Utf8PathBuf, SettingsError> {
        let folder = Self::file_trust_folder(path.as_ref())?;
        self.trust_set(&folder, TrustKind::Dir, TrustDecision::Trusted)
            .await?;
        self.file_trust_revoke(path.as_ref()).await?;
        Ok(folder)
    }

    /// The deepest trusted folder above `path`, when one is; what the trust
    /// prompt shows as "inside a trusted folder" (DL-428 item 4).
    ///
    /// # Errors
    /// As [`trust_binding`](Self::trust_binding).
    pub async fn file_trusted_folder(
        &self,
        path: impl AsRef<Utf8Path>,
    ) -> Result<Option<Utf8PathBuf>, SettingsError> {
        Ok(match self.trust_binding(path).await? {
            crate::TrustBinding::Trusted { root, .. } => Some(root),
            _ => None,
        })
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

    /// DL-428, DL-459, DL-677 item 3: a file inside a trusted folder opens with
    /// no question, whatever its content, and however deep it sits.
    #[tokio::test]
    async fn a_file_inside_a_trusted_folder_opens_without_asking() {
        let db = db().await;
        db.trust_set("/w", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        for (path, sha) in [("/w/paper.pdf", A), ("/w/a/b/c.png", B)] {
            assert_eq!(
                db.file_open_trust(path, sha).await.unwrap(),
                FileTrust::Trusted,
                "{path}"
            );
        }
        // Outside every trusted folder: asked, including a like-named sibling
        // and a case variant of the trusted folder.
        for path in ["/v/paper.pdf", "/w2/paper.pdf", "/W/paper.pdf"] {
            assert_eq!(
                db.file_open_trust(path, A).await.unwrap(),
                FileTrust::Unknown,
                "{path}"
            );
        }
        // A denied folder carved inside the trusted one is not opened.
        db.trust_set("/w/secret", TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/w/secret/x.pdf", A).await.unwrap(),
            FileTrust::Denied
        );
    }

    /// DL-428 item 2: "Don't open" stays remembered for that file, even inside
    /// a trusted folder; new content at that path is the folder's to decide.
    #[tokio::test]
    async fn a_remembered_dont_open_holds_inside_a_trusted_folder() {
        let db = db().await;
        db.trust_set("/w", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        db.file_trust_set("/w/paper.pdf", A, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/w/paper.pdf", A).await.unwrap(),
            FileTrust::Denied
        );
        assert_eq!(
            db.file_open_trust("/w/paper.pdf", B).await.unwrap(),
            FileTrust::Trusted
        );
        // Outside every trusted folder, new content says it changed.
        db.file_trust_set("/v/paper.pdf", A, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/v/paper.pdf", B).await.unwrap(),
            FileTrust::Changed
        );
    }

    /// DL-534 item 1: a file the person attached opens wherever it lives, and
    /// that trust never widens to the folder it came from.
    #[tokio::test]
    async fn a_file_the_person_attached_opens_and_trusts_no_folder() {
        let db = db().await;
        db.file_trust_own_attach("/v/mine.png", A).await.unwrap();
        assert_eq!(
            db.file_open_trust("/v/mine.png", A).await.unwrap(),
            FileTrust::Trusted
        );
        assert_eq!(
            db.file_open_trust("/v/theirs.png", A).await.unwrap(),
            FileTrust::Unknown
        );
        assert_eq!(
            db.trust_check("/v/mine.png").await.unwrap(),
            TrustDecision::Unknown
        );
    }

    /// DL-680 item 2: a folder marked "don't trust" beats an older per-file
    /// "trusted" answer for a file inside it; with no folder row, the old
    /// answer still holds.
    #[tokio::test]
    async fn a_denied_folder_beats_an_old_per_file_trusted_answer() {
        let db = db().await;
        db.file_trust_set("/d/old.pdf", A, TrustDecision::Trusted)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/d/old.pdf", A).await.unwrap(),
            FileTrust::Trusted,
            "no folder row: the old answer holds"
        );
        db.trust_set("/d", TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/d/old.pdf", A).await.unwrap(),
            FileTrust::Denied
        );
    }

    /// DL-680 item 2 with DL-534: the person's own attach opens even under a
    /// folder marked "don't trust"; a later "Don't open" still holds it back.
    #[tokio::test]
    async fn an_own_attach_opens_under_a_denied_folder() {
        let db = db().await;
        db.trust_set("/d", TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();
        db.file_trust_own_attach("/d/mine.pdf", A).await.unwrap();
        assert_eq!(
            db.file_open_trust("/d/mine.pdf", A).await.unwrap(),
            FileTrust::Trusted
        );
        // New bytes at that path are not what the person attached.
        assert_eq!(
            db.file_open_trust("/d/mine.pdf", B).await.unwrap(),
            FileTrust::Denied
        );
        // A "Don't open" replaces the attach's trust, and the attach mark
        // goes with it.
        db.file_trust_set("/d/mine.pdf", A, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/d/mine.pdf", A).await.unwrap(),
            FileTrust::Denied
        );
        db.file_trust_set("/d/mine.pdf", A, TrustDecision::Trusted)
            .await
            .unwrap();
        assert_eq!(
            db.file_open_trust("/d/mine.pdf", A).await.unwrap(),
            FileTrust::Denied,
            "a per-file trusted that is not an attach does not beat the folder"
        );
    }

    /// DL-428 item 1: one answer trusts the file's folder, so every other file
    /// in it opens too, and a kept "Don't open" for that file is replaced.
    #[tokio::test]
    async fn trusting_a_file_trusts_its_folder_once() {
        let db = db().await;
        db.file_trust_set("/v/a/paper.pdf", A, TrustDecision::Denied)
            .await
            .unwrap();
        let folder = db
            .file_trust_grant_folder("/v/a/./paper.pdf")
            .await
            .unwrap();
        assert_eq!(folder, Utf8PathBuf::from("/v/a"));
        for path in ["/v/a/paper.pdf", "/v/a/other.png", "/v/a/deep/x.md"] {
            assert_eq!(
                db.file_open_trust(path, A).await.unwrap(),
                FileTrust::Trusted,
                "{path}"
            );
        }
        // Only that folder: its parent and siblings still ask.
        for path in ["/v/b.pdf", "/v/b/paper.pdf"] {
            assert_eq!(
                db.file_open_trust(path, A).await.unwrap(),
                FileTrust::Unknown,
                "{path}"
            );
        }
        assert_eq!(
            db.file_trusted_folder("/v/a/deep/x.md").await.unwrap(),
            Some(Utf8PathBuf::from("/v/a"))
        );
        assert_eq!(db.file_trusted_folder("/v/b.pdf").await.unwrap(), None);
        // A file at the filesystem root names no folder an answer may trust.
        assert!(matches!(
            db.file_trust_grant_folder("/x.pdf").await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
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
