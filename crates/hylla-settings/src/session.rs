//! Durable GDD working-band ownership and its exact committed base.
//!
//! The base is supplied from a committed corpus read. A working band's number
//! cannot recover that snapshot: raw committed snapshots can share one band.
//! Legacy rows keep a missing base and cannot authorize new-node writes.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hylla_model::Snapshot;

use crate::db::Value;
use crate::retry::count_returned_with_lock_retry;
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

fn next_generation() -> i64 {
    static BASE: OnceLock<i64> = OnceLock::new();
    static SEQ: AtomicI64 = AtomicI64::new(0);
    let base = *BASE.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX / 2))
    });
    base.wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed))
}

fn optional_text(value: Option<&str>) -> Value {
    value.map_or(Value::Null, |value| Value::Text(value.to_owned()))
}

/// One durable band owner. `base = None` means the base was never recorded.
/// Neither a reader nor adoption may fill it from the band's number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GddSession {
    /// The session identity; both identity axes may be absent for an unbound caller.
    pub session_id: Option<String>,
    /// The shadow identity, compared with NULL-safe equality.
    pub shadow_id: Option<String>,
    /// Owner token for generation-conditioned release and adoption.
    pub generation: i64,
    /// Exact committed snapshot, including raw, unscaled committed values.
    pub base: Option<Snapshot>,
}

/// Outcome of an explicit identity-and-base claim. Refusals do not change the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionBind {
    /// First owner. Capture this generation for release on write failure.
    Bound {
        /// Fresh owner token.
        generation: i64,
        /// Exact durable committed base.
        base: Snapshot,
    },
    /// Same identity and exact base. Supersedes any earlier release token.
    Matched {
        /// Fresh owner token.
        generation: i64,
        /// Exact durable committed base.
        base: Snapshot,
    },
    /// Another identity owns this band.
    Conflict {
        /// Current session identity.
        session_id: Option<String>,
        /// Current shadow identity.
        shadow_id: Option<String>,
    },
    /// Same identity, but the supplied base differs. The original base stays put.
    BaseConflict {
        /// The base already pinned to this band.
        base: Snapshot,
    },
    /// A legacy owner has no proven base. Refuse new-node writes; never backfill.
    MissingBase,
}

/// Resume changes ownership without clearing the base or opening a rebind gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAdopt {
    /// The captured owner was still current and its base was preserved.
    Adopted {
        /// Fresh owner token; the former owner's pending release now no-ops.
        generation: i64,
        /// Exact durable committed base.
        base: Snapshot,
    },
    /// The captured generation no longer owns the row, or the row is absent.
    Stale,
    /// The current row has no proven base. Ownership is unchanged.
    MissingBase,
}

impl SettingsDb {
    /// Claims a band with an explicit exact committed `base`.
    ///
    /// The caller must obtain `base` from committed corpus state, not from
    /// `Snapshot::committed(band)`. Raw committed snapshots are valid; modulo
    /// arithmetic cannot distinguish them from scaled working snapshots here.
    /// `(None, None)` is supported and compared like every other identity.
    ///
    /// A continuation updates its generation only when BOTH identity and base
    /// match in the same SQL statement. Legacy NULL bases stay missing even when
    /// the caller supplies a candidate. Only Bound/Matched authorize a write
    /// that needs the base. A vanished row fails loud instead of authorizing it.
    ///
    /// # Errors
    /// Negative base, database/time failures, or a row lost during classification.
    pub async fn gdd_session_bind_or_check(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
        session_id: Option<&str>,
        shadow_id: Option<&str>,
        base: Snapshot,
    ) -> Result<SessionBind, SettingsError> {
        if base.value() < 0 {
            return Err(SettingsError::InvalidGddSessionBase {
                value: base.value(),
            });
        }
        let now = util::now_rfc3339()?;
        let generation = next_generation();
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Integer(band),
            optional_text(session_id),
            optional_text(shadow_id),
            Value::Text(now),
            Value::Integer(generation),
            Value::Integer(base.value()),
        ];
        let inserted = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "INSERT INTO gdd_sessions
                     (artifact_id, branch, band, session_id, shadow_id, bound_at, generation, base_snapshot)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(artifact_id, branch, band) DO NOTHING
                     RETURNING generation",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if inserted == 1 {
            return Ok(SessionBind::Bound { generation, base });
        }
        let updated = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE gdd_sessions SET generation = ?7, bound_at = ?6
                     WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3
                       AND session_id IS ?4 AND shadow_id IS ?5
                       AND base_snapshot = ?8
                     RETURNING generation",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if updated == 1 {
            return Ok(SessionBind::Matched { generation, base });
        }
        let current = self.gdd_session_get(artifact_id, branch, band).await?
            .ok_or_else(|| SettingsError::CorruptRow(format!(
                "gdd_sessions row for ({artifact_id}, {branch}, {band}) vanished between bind and check"
            )))?;
        if current.session_id.as_deref() != session_id || current.shadow_id.as_deref() != shadow_id
        {
            return Ok(SessionBind::Conflict {
                session_id: current.session_id,
                shadow_id: current.shadow_id,
            });
        }
        match current.base {
            None => Ok(SessionBind::MissingBase),
            Some(pinned) if pinned != base => Ok(SessionBind::BaseConflict { base: pinned }),
            // A concurrent adopter can restore this identity after our UPDATE
            // refused it. A read alone must never grant a generation claim.
            Some(_) => Err(SettingsError::CorruptRow(format!(
                "gdd_sessions row for ({artifact_id}, {branch}, {band}) changed during claim"
            ))),
        }
    }

    /// Reads ownership and the exact base without claiming a new generation.
    ///
    /// # Errors
    /// Database failures or a corrupt stored base.
    pub async fn gdd_session_get(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
    ) -> Result<Option<GddSession>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT session_id, shadow_id, generation, base_snapshot FROM gdd_sessions
             WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3",
                [
                    Value::Text(artifact_id.to_owned()),
                    Value::Text(branch.to_owned()),
                    Value::Integer(band),
                ],
            )
            .await
            .seal()?;
        let Some(row) = rows.next() else {
            return Ok(None);
        };
        let base: Option<i64> = row.get(3).seal()?;
        if base.is_some_and(|value| value < 0) {
            return Err(SettingsError::CorruptRow(
                "negative gdd_sessions.base_snapshot".into(),
            ));
        }
        Ok(Some(GddSession {
            session_id: row.get(0).seal()?,
            shadow_id: row.get(1).seal()?,
            generation: row.get(2).seal()?,
            base: base.map(Snapshot::new),
        }))
    }

    /// Adopts the owner read by `gdd_session_get` using its captured generation.
    /// The base is preserved in place, never supplied or reconstructed by resume.
    /// Only the authorized resume path should call this ownership-changing API.
    /// Both new identity axes may be absent for an unbound caller.
    ///
    /// # Errors
    /// Database/time failures or a corrupt stored base.
    pub async fn gdd_session_adopt(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
        expected_generation: i64,
        session_id: Option<&str>,
        shadow_id: Option<&str>,
    ) -> Result<SessionAdopt, SettingsError> {
        let generation = next_generation();
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Integer(band),
            Value::Integer(expected_generation),
            optional_text(session_id),
            optional_text(shadow_id),
            Value::Integer(generation),
            Value::Text(util::now_rfc3339()?),
        ];
        // RETURNING reads the preserved base in the same atomic claim, not in a
        // later read that could observe another owner's row.
        let mut rows = self
            .conn()
            .query(
                "UPDATE gdd_sessions
             SET session_id = ?5, shadow_id = ?6, generation = ?7, bound_at = ?8
             WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3 AND generation = ?4
               AND base_snapshot IS NOT NULL AND base_snapshot >= 0
             RETURNING base_snapshot",
                params,
            )
            .await
            .seal()?;
        if let Some(row) = rows.next() {
            let base: i64 = row.get(0).seal()?;
            return Ok(SessionAdopt::Adopted {
                generation,
                base: Snapshot::new(base),
            });
        }
        match self.gdd_session_get(artifact_id, branch, band).await? {
            Some(current)
                if current.generation == expected_generation && current.base.is_none() =>
            {
                Ok(SessionAdopt::MissingBase)
            }
            _ => Ok(SessionAdopt::Stale),
        }
    }

    /// Resolves a promoted or abandoned band. Resume uses adoption, not clear.
    /// For write-failure cleanup, use the generation-conditioned variant instead.
    ///
    /// # Errors
    /// Database failures.
    pub async fn gdd_session_clear(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Integer(band),
        ];
        let affected = count_returned_with_lock_retry(
            || self.conn().query(
                "DELETE FROM gdd_sessions WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3 RETURNING band",
                params.clone(),
            ),
            |_| std::future::ready(()),
        ).await?;
        Ok(affected > 0)
    }

    /// Releases only the captured owner, never a successor's claim (ABA safety).
    ///
    /// # Errors
    /// Database failures.
    pub async fn gdd_session_clear_generation(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
        generation: i64,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Integer(band),
            Value::Integer(generation),
        ];
        let affected = count_returned_with_lock_retry(
            || self.conn().query(
                "DELETE FROM gdd_sessions WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3 AND generation = ?4 RETURNING band",
                params.clone(),
            ),
            |_| std::future::ready(()),
        ).await?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        (dir, path)
    }

    #[tokio::test]
    async fn exact_base_survives_reopen_and_refuses_same_band_drift_without_mutation() {
        let (_dir, path) = file();
        // Raw committed values 7 and 8 share band zero. Neither is committed(0).
        let base = Snapshot::new(7);
        let g1 = {
            let db = SettingsDb::open(&path).await.expect("open");
            let SessionBind::Bound {
                generation,
                base: stored,
            } = db
                .gdd_session_bind_or_check("art", "main", 0, Some("s"), None, base)
                .await
                .expect("bind")
            else {
                panic!("bound")
            };
            assert_eq!(stored, base);
            generation
        };
        let db = SettingsDb::open(&path).await.expect("reopen");
        let before = db
            .gdd_session_get("art", "main", 0)
            .await
            .expect("read")
            .expect("owner");
        assert_eq!(before.base, Some(base));
        assert_eq!(before.generation, g1);
        assert_eq!(
            db.gdd_session_bind_or_check("art", "main", 0, Some("s"), None, Snapshot::new(8))
                .await
                .expect("refuse"),
            SessionBind::BaseConflict { base }
        );
        assert_eq!(
            db.gdd_session_get("art", "main", 0).await.expect("read"),
            Some(before.clone())
        );
        assert_eq!(
            db.gdd_session_bind_or_check("art", "main", 0, Some("s"), Some("rival-shadow"), base)
                .await
                .expect("shadow conflict"),
            SessionBind::Conflict {
                session_id: Some("s".into()),
                shadow_id: None
            }
        );
        assert_eq!(
            db.gdd_session_bind_or_check("art", "main", 0, Some("rival"), None, base)
                .await
                .expect("session conflict"),
            SessionBind::Conflict {
                session_id: Some("s".into()),
                shadow_id: None
            }
        );
        assert_eq!(
            db.gdd_session_get("art", "main", 0).await.expect("read"),
            Some(before)
        );
        let SessionBind::Matched {
            generation: g2,
            base: stored,
        } = db
            .gdd_session_bind_or_check("art", "main", 0, Some("s"), None, base)
            .await
            .expect("continue")
        else {
            panic!("matched")
        };
        assert_eq!(stored, base);
        assert_ne!(g1, g2);
        assert!(
            !db.gdd_session_clear_generation("art", "main", 0, g1)
                .await
                .expect("stale release")
        );
        assert!(
            db.gdd_session_clear_generation("art", "main", 0, g2)
                .await
                .expect("release")
        );
        assert!(
            !db.gdd_session_clear("art", "main", 0)
                .await
                .expect("idempotent clear")
        );
        assert!(matches!(
            db.gdd_session_bind_or_check("art", "main", 0, Some("next"), None, Snapshot::new(8))
                .await
                .expect("new owner"),
            SessionBind::Bound {
                base: Snapshot(8),
                ..
            }
        ));
    }

    #[tokio::test]
    async fn unbound_owner_and_resume_preserve_base_and_invalidate_old_release() {
        let (_dir, path) = file();
        let db = SettingsDb::open(&path).await.expect("open");
        let base = Snapshot::new(23);
        let SessionBind::Bound { generation: g1, .. } = db
            .gdd_session_bind_or_check("art", "main", 0, None, None, base)
            .await
            .expect("unbound owner")
        else {
            panic!("bound")
        };
        let SessionBind::Matched {
            generation: g2,
            base: stored,
        } = db
            .gdd_session_bind_or_check("art", "main", 0, None, None, base)
            .await
            .expect("unbound continuation")
        else {
            panic!("matched")
        };
        assert_eq!(stored, base);
        assert!(
            !db.gdd_session_clear_generation("art", "main", 0, g1)
                .await
                .expect("stale release")
        );
        assert_eq!(
            db.gdd_session_adopt("art", "main", 0, g1, Some("resume"), None)
                .await
                .expect("stale adoption"),
            SessionAdopt::Stale
        );
        let SessionAdopt::Adopted {
            generation: g3,
            base: adopted,
        } = db
            .gdd_session_adopt("art", "main", 0, g2, Some("resume"), Some("shadow"))
            .await
            .expect("adopt")
        else {
            panic!("adopted")
        };
        assert_eq!(adopted, base);
        assert_ne!(g2, g3);
        assert!(
            !db.gdd_session_clear_generation("art", "main", 0, g2)
                .await
                .expect("old owner's release")
        );
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(
            db.gdd_session_get("art", "main", 0).await.expect("read"),
            Some(GddSession {
                session_id: Some("resume".into()),
                shadow_id: Some("shadow".into()),
                generation: g3,
                base: Some(base),
            })
        );
        let SessionAdopt::Adopted {
            generation: g4,
            base: adopted,
        } = db
            .gdd_session_adopt("art", "main", 0, g3, None, None)
            .await
            .expect("adopt to unbound")
        else {
            panic!("adopted")
        };
        assert_eq!(adopted, base);
        assert!(
            !db.gdd_session_clear_generation("art", "main", 0, g3)
                .await
                .expect("stale release")
        );
        assert!(
            db.gdd_session_clear_generation("art", "main", 0, g4)
                .await
                .expect("current release")
        );
    }

    #[tokio::test]
    async fn independent_keys_keep_their_own_exact_bases() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (artifact, branch, band, value) in [
            ("a", "main", 0, 7),
            ("a", "main", 1, 8),
            ("a", "side", 0, 9),
            ("b", "main", 0, 10),
        ] {
            let base = Snapshot::new(value);
            assert!(
                matches!(db.gdd_session_bind_or_check(artifact, branch, band, None, None, base)
                .await.expect("bind"), SessionBind::Bound { base: stored, .. } if stored == base)
            );
            assert_eq!(
                db.gdd_session_get(artifact, branch, band)
                    .await
                    .expect("read")
                    .expect("owner")
                    .base,
                Some(base)
            );
        }
    }

    #[tokio::test]
    async fn independent_connections_cannot_claim_two_bases_for_one_identity() {
        let (_dir, path) = file();
        let first = SettingsDb::open(&path).await.expect("first connection");
        let second = SettingsDb::open(&path).await.expect("second connection");
        let (left, right) = tokio::join!(
            first.gdd_session_bind_or_check("a", "main", 0, Some("s"), None, Snapshot::new(7)),
            second.gdd_session_bind_or_check("a", "main", 0, Some("s"), None, Snapshot::new(8)),
        );
        let (generation, base) = match (left.expect("left"), right.expect("right")) {
            (
                SessionBind::Bound { generation, base },
                SessionBind::BaseConflict { base: refused },
            )
            | (
                SessionBind::BaseConflict { base: refused },
                SessionBind::Bound { generation, base },
            ) => {
                assert_eq!(refused, base);
                (generation, base)
            }
            outcomes => panic!("one exact base must win, got {outcomes:?}"),
        };
        let current = first
            .gdd_session_get("a", "main", 0)
            .await
            .expect("read")
            .expect("owner");
        assert_eq!(current.base, Some(base));
        assert_eq!(
            current.generation, generation,
            "refusal cannot refresh ownership"
        );
    }

    #[tokio::test]
    async fn negative_base_is_refused_before_any_row_is_written() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.gdd_session_bind_or_check("a", "main", 0, None, None, Snapshot::new(-1))
                .await,
            Err(SettingsError::InvalidGddSessionBase { value: -1 })
        ));
        assert_eq!(
            db.gdd_session_get("a", "main", 0).await.expect("read"),
            None
        );
    }
}
