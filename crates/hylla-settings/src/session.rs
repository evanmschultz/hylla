//! GDD edit-session identity registry (D7/D8, DL-82(5) full-equality binding).
//!
//! Closes the DL-84 S2 cross-shadow-session clobber: the pre-D7 authority gate
//! only PRESENCE-checked a bound spawn's [`crate::TrustBinding`]-adjacent shadow
//! identity, so TWO distinct session identities computing the SAME working band
//! (identical artifact head) could each land open rows in it — the second
//! silently clobbering the first's uncommitted work. This table pins a working
//! band to the FIRST identity that writes it: a later write by a DIFFERENT
//! identity is a fail-loud [`SessionBind::Conflict`], never a silent adoption.
//!
//! KEY = `(artifact_id, branch, band)` (the band a session's writes target),
//! VALUE = the pinning `(session_id, shadow_id)` identity. Band-keyed (NOT
//! identity-keyed) is load-bearing: S2 is the band→identity direction (one band,
//! two identities), which an identity-keyed row cannot detect. The MCP GDD
//! commit + abandon legs CLEAR the row for a promoted/discarded band so the next
//! session rebinds cleanly.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use libsql::Value;

use crate::retry::count_returned_with_lock_retry;
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

/// A fresh, process-monotone OWNER TOKEN for a session-pin bind/continuation
/// (finding 3). Seeded ONCE from wall-clock nanos so distinct PROCESSES start far
/// apart (a prior process's captured generation can never collide with — and thus
/// never spuriously clear — this process's pin), then strictly increments per
/// call so two binds within THIS process are always distinguishable. The value is
/// only ever compared for equality by the generation-conditioned clear; its
/// magnitude is irrelevant.
fn next_generation() -> i64 {
    static BASE: OnceLock<i64> = OnceLock::new();
    static SEQ: AtomicI64 = AtomicI64::new(0);
    let base = *BASE.get_or_init(|| {
        // Nanos fit a positive i64 until year 2262; a clock error floors to 0.
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX / 2))
    });
    base.wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed))
}

/// Outcome of a [`SettingsDb::gdd_session_bind_or_check`] first-or-equal probe.
///
/// The registry is a full-equality gate: the FIRST write for a band BINDS its
/// identity; every later write must present the SAME identity. A divergent
/// identity is [`Self::Conflict`] (the S2 clobber the caller maps to a typed
/// fail-loud reject), never a silent overwrite.
///
/// [`Self::Bound`]/[`Self::Matched`] BOTH carry the fresh `generation` this call
/// ATOMICALLY claimed on the row (finding 3): the caller captures it and clears
/// ONLY `WHERE generation = <captured>`, so a stale async clear from a prior
/// bind — whose generation this claim has since superseded — no-ops instead of
/// erasing a live successor's pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionBind {
    /// The band was unbound — this write BOUND its identity (first write wins).
    /// Carries the freshly-claimed owner `generation`.
    Bound {
        /// The owner token this bind stamped on the row (release clears `WHERE`
        /// it).
        generation: i64,
    },
    /// The band was already bound to the SAME identity — this write is a
    /// legitimate continuation. It ATOMICALLY re-stamped a FRESH `generation`, so
    /// any earlier binder's pending generation-conditioned clear is now invalid
    /// (finding 3 ABA close).
    Matched {
        /// The owner token this continuation re-stamped on the row.
        generation: i64,
    },
    /// The band is bound to a DIFFERENT identity — the presenting write is a
    /// rival session clobbering another's band. Carries the identity currently
    /// pinned so the caller's typed reject names it.
    Conflict {
        /// The `session_id` currently pinned to the band (`None` if unpinned on
        /// that axis).
        session_id: Option<String>,
        /// The `shadow_id` currently pinned to the band (`None` if unpinned).
        shadow_id: Option<String>,
    },
}

impl SettingsDb {
    /// Binds `(session_id, shadow_id)` to `(artifact_id, branch, band)` on the
    /// FIRST write, or verifies a later write presents the SAME identity
    /// (DL-82(5) full equality) — and in BOTH cases ATOMICALLY claims a FRESH
    /// owner `generation` on the row (finding 3):
    ///
    /// - `INSERT ... ON CONFLICT DO NOTHING` is the atomic bind primitive: exactly
    ///   one racing first-writer's insert lands (a returned row ⇒
    ///   [`SessionBind::Bound`], stamping this call's generation);
    /// - on conflict, a single `UPDATE ... WHERE <identity matches> RETURNING
    ///   generation` claims a fresh generation for the SAME-identity continuation
    ///   ([`SessionBind::Matched`]) in ONE statement — no read-then-write window,
    ///   so a same-identity continuation's claim atomically supersedes any earlier
    ///   binder's captured generation (whose async clear then no-ops);
    /// - a `RETURNING`-empty update means the row is bound to a DIFFERENT identity
    ///   (or vanished): a follow-up `SELECT` classifies [`SessionBind::Conflict`]
    ///   (row present, divergent) vs a raced clear (row absent → fail-loud).
    ///
    /// Identity comparison is NULL-safe (`IS`), so a `(session, NULL)` continuation
    /// matches its own bind. At least one of `session_id`/`shadow_id` is `Some`
    /// (the caller's non-hollow presence gate); a fully-null identity pins nothing.
    ///
    /// # Errors
    /// Driver failures on the insert/update/select or a corrupt reconstructed row.
    pub async fn gdd_session_bind_or_check(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
        session_id: Option<&str>,
        shadow_id: Option<&str>,
    ) -> Result<SessionBind, SettingsError> {
        let now = util::now_rfc3339()?;
        let generation = next_generation();
        let opt = |v: Option<&str>| v.map_or(Value::Null, |s| Value::Text(s.to_string()));
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let bind_params = vec![
            Value::Text(artifact_id.to_string()),
            Value::Text(branch.to_string()),
            Value::Integer(band),
            opt(session_id),
            opt(shadow_id),
            Value::Text(now.clone()),
            Value::Integer(generation),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "INSERT INTO gdd_sessions
                     (artifact_id, branch, band, session_id, shadow_id, bound_at, generation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(artifact_id, branch, band) DO NOTHING
                 RETURNING generation",
                    bind_params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if affected == 1 {
            return Ok(SessionBind::Bound { generation });
        }
        // Already bound: ATOMICALLY re-stamp the fresh generation IFF the pinned
        // identity matches (NULL-safe `IS`). A returned row ⇒ same-identity
        // continuation; the single statement leaves no read->write window for a
        // concurrent clear to slip through.
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let claim_params = vec![
            Value::Text(artifact_id.to_string()),
            Value::Text(branch.to_string()),
            Value::Integer(band),
            opt(session_id),
            opt(shadow_id),
            Value::Text(now),
            Value::Integer(generation),
        ];
        let updated = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE gdd_sessions
                    SET generation = ?7, bound_at = ?6
                  WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3
                    AND session_id IS ?4 AND shadow_id IS ?5
                RETURNING generation",
                    claim_params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if updated == 1 {
            return Ok(SessionBind::Matched { generation });
        }
        // No row updated: either a DIFFERENT identity holds the band, or a
        // concurrent clear removed it between the insert and the update. Read to
        // classify.
        let mut rows = self
            .conn()
            .query(
                "SELECT session_id, shadow_id FROM gdd_sessions
                 WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3",
                [
                    Value::Text(artifact_id.to_string()),
                    Value::Text(branch.to_string()),
                    Value::Integer(band),
                ],
            )
            .await
            .seal()?;
        let row = rows.next().await.seal()?.ok_or_else(|| {
            // The row vanished between the insert-noop and this select — a
            // concurrent clear raced in. Fail LOUD (the retry re-binds cleanly),
            // never coerce.
            SettingsError::CorruptRow(format!(
                "gdd_sessions row for ({artifact_id}, {branch}, {band}) vanished between bind and check"
            ))
        })?;
        Ok(SessionBind::Conflict {
            session_id: row.get(0).seal()?,
            shadow_id: row.get(1).seal()?,
        })
    }

    /// Clears the registry row pinning `(artifact_id, branch, band)`
    /// UNCONDITIONALLY, returning `true` iff a row existed. Called by the GDD
    /// commit (band promoted) + abandon (band discarded) + resume (pin handed off)
    /// legs — a band-RESOLVING op removes the pin regardless of its current owner
    /// generation. Idempotent: a second clear is a `false` return, never an error.
    ///
    /// The GENERATION-CONDITIONED variant [`Self::gdd_session_clear_generation`] is
    /// what the release-on-FAILURE guard uses instead (finding 3), so a stale
    /// async clear cannot erase a live successor's pin.
    ///
    /// # Errors
    /// Driver failures on the delete.
    pub async fn gdd_session_clear(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
    ) -> Result<bool, SettingsError> {
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(artifact_id.to_string()),
            Value::Text(branch.to_string()),
            Value::Integer(band),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM gdd_sessions
                 WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3
                 RETURNING band",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// GENERATION-CONDITIONED clear (finding 3): deletes the pin row ONLY while its
    /// `generation` still equals `generation` — the owner token the releasing guard
    /// captured when it bound. Returns `true` iff a row was deleted. This is the
    /// release-on-FAILURE primitive for the first-write session-pin guard: if a
    /// same-identity successor has since re-stamped a FRESH generation (a
    /// continuation that LANDED rows), the stale token no longer matches and the
    /// clear no-ops — so a delayed async drop-clear from a refused first write can
    /// never erase the successor's live pin (the ABA the key-only clear allowed).
    ///
    /// # Errors
    /// Driver failures on the delete.
    pub async fn gdd_session_clear_generation(
        &self,
        artifact_id: &str,
        branch: &str,
        band: i64,
        generation: i64,
    ) -> Result<bool, SettingsError> {
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(artifact_id.to_string()),
            Value::Text(branch.to_string()),
            Value::Integer(band),
            Value::Integer(generation),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM gdd_sessions
                 WHERE artifact_id = ?1 AND branch = ?2 AND band = ?3
                   AND generation = ?4
                 RETURNING band",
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
        SettingsDb::open_in_memory().await.expect("open")
    }

    /// First write BINDS; a same-identity re-write MATCHES with a FRESH generation
    /// (strictly newer than the bind's); a divergent identity CONFLICTS naming the
    /// pinned identity (DL-84 S2 clobber reject).
    #[tokio::test]
    async fn bind_then_match_then_conflict() {
        let db = db().await;
        let SessionBind::Bound { generation: g1 } = db
            .gdd_session_bind_or_check("art", "main", 1, Some("sess-a"), None)
            .await
            .expect("bind")
        else {
            panic!("first write must BIND");
        };
        let SessionBind::Matched { generation: g2 } = db
            .gdd_session_bind_or_check("art", "main", 1, Some("sess-a"), None)
            .await
            .expect("match")
        else {
            panic!("same-identity re-write must MATCH");
        };
        assert!(g2 > g1, "the continuation claims a fresh, newer generation");
        assert_eq!(
            db.gdd_session_bind_or_check("art", "main", 1, Some("sess-b"), None)
                .await
                .expect("conflict"),
            SessionBind::Conflict {
                session_id: Some("sess-a".into()),
                shadow_id: None,
            }
        );
    }

    /// A different BAND is an independent slot — same identity binds each.
    #[tokio::test]
    async fn distinct_bands_bind_independently() {
        let db = db().await;
        assert!(matches!(
            db.gdd_session_bind_or_check("art", "main", 1, Some("s"), None)
                .await
                .expect("band 1"),
            SessionBind::Bound { .. }
        ));
        assert!(matches!(
            db.gdd_session_bind_or_check("art", "main", 2, Some("s"), None)
                .await
                .expect("band 2"),
            SessionBind::Bound { .. }
        ));
    }

    /// Clearing a band lets the NEXT identity rebind it (commit/abandon cleanup).
    #[tokio::test]
    async fn clear_frees_the_band_for_rebind() {
        let db = db().await;
        db.gdd_session_bind_or_check("art", "main", 1, Some("sess-a"), None)
            .await
            .expect("bind");
        assert!(db.gdd_session_clear("art", "main", 1).await.expect("clear"));
        assert!(
            !db.gdd_session_clear("art", "main", 1)
                .await
                .expect("idempotent")
        );
        // A fresh identity now binds the freed band.
        assert!(matches!(
            db.gdd_session_bind_or_check("art", "main", 1, Some("sess-b"), None)
                .await
                .expect("rebind"),
            SessionBind::Bound { .. }
        ));
    }

    /// The shadow_id axis participates in equality: same session_id but a
    /// divergent shadow_id still CONFLICTS.
    #[tokio::test]
    async fn shadow_id_participates_in_equality() {
        let db = db().await;
        db.gdd_session_bind_or_check("art", "main", 1, Some("s"), Some("shadow-a"))
            .await
            .expect("bind");
        assert_eq!(
            db.gdd_session_bind_or_check("art", "main", 1, Some("s"), Some("shadow-b"))
                .await
                .expect("conflict"),
            SessionBind::Conflict {
                session_id: Some("s".into()),
                shadow_id: Some("shadow-a".into()),
            }
        );
    }

    /// FINDING 3 (ABA): a stale generation-conditioned clear from an earlier
    /// binder must NOT erase a live successor's pin. `A` binds (gen g1); a
    /// same-identity continuation `B` re-stamps a fresh generation (g2 > g1);
    /// `A`'s delayed `clear_generation(g1)` then NO-OPS (row is g2), so the pin
    /// survives — while a clear at the CURRENT generation still removes it.
    #[tokio::test]
    async fn stale_generation_clear_is_a_noop_but_current_generation_clears() {
        let db = db().await;
        let SessionBind::Bound { generation: g1 } = db
            .gdd_session_bind_or_check("art", "main", 1, Some("sess-a"), None)
            .await
            .expect("bind A")
        else {
            panic!("bind");
        };
        let SessionBind::Matched { generation: g2 } = db
            .gdd_session_bind_or_check("art", "main", 1, Some("sess-a"), None)
            .await
            .expect("continue B")
        else {
            panic!("match");
        };
        assert!(g2 > g1);
        // A's stale clear (captured g1) must NOT delete B's live pin.
        assert!(
            !db.gdd_session_clear_generation("art", "main", 1, g1)
                .await
                .expect("stale clear"),
            "a stale-generation clear must no-op"
        );
        // The pin is still live: a divergent identity still CONFLICTS.
        assert!(matches!(
            db.gdd_session_bind_or_check("art", "main", 1, Some("rival"), None)
                .await
                .expect("still bound"),
            SessionBind::Conflict { .. }
        ));
        // A clear at the CURRENT generation removes it.
        assert!(
            db.gdd_session_clear_generation("art", "main", 1, g2)
                .await
                .expect("current clear"),
            "the current-generation clear removes the pin"
        );
    }
}
