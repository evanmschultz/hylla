//! Leased claims on the enrichment ready frontier, so concurrent callers each
//! take different units instead of all summarizing the same ones.
//!
//! Claims are coordination only: a summary's completion is durable on the node
//! itself, so a lost or lapsed claim costs at most a duplicated unit. The lease
//! length and whether another caller may submit a held node are one declared
//! `settings` row ([`ENRICHMENT_CLAIM_POLICY_KEY`]); an absent row is the
//! caller's to refuse, never a compiled fallback.
//!
//! Every write is ONE statement, so two handles on the same file — two
//! processes, or two tasks — can never both hold a node: the free-check and the
//! insert are not separable by a rival.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::db::Value;
use crate::retry::{
    count_returned_with_lock_retry_observed, query_first_row_with_lock_retry_observed,
};
use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

/// The `settings` key holding [`EnrichmentClaimPolicy`].
pub const ENRICHMENT_CLAIM_POLICY_KEY: &str = "enrichment.claim_policy";

const SEED_ENRICHMENT_CLAIM_POLICY: &str = include_str!("../seed/enrichment_claim_policy.json");

/// How long a claim holds and who may complete a held node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrichmentClaimPolicy {
    /// Lease length; a claim not released within it is offered again.
    pub lease_ms: NonZeroU64,
    /// Whether a caller other than the holder may submit a held node.
    pub foreign_submit: bool,
}

/// A non-empty caller identity a claim is held under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClaimCaller(String);

/// A caller identity that is empty or whitespace-only: it could not tell two
/// callers apart, so it would make every claim everyone's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("claim caller id must be non-empty")]
pub struct InvalidClaimCaller;

impl ClaimCaller {
    /// Validates `raw` as a caller identity.
    ///
    /// # Errors
    /// [`InvalidClaimCaller`] for an empty or whitespace-only id.
    pub fn new(raw: impl Into<String>) -> Result<Self, InvalidClaimCaller> {
        let raw = raw.into();
        if raw.trim().is_empty() {
            return Err(InvalidClaimCaller);
        }
        Ok(Self(raw))
    }

    /// The identity as given.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One live claim on one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrichmentClaim {
    /// The held node.
    pub node_id: String,
    /// Who holds it.
    pub caller: String,
    /// Shared by every node claimed in the same unit acquisition.
    pub claim_id: String,
    /// Unix epoch milliseconds the claim was taken.
    pub claimed_at_ms: i64,
    /// Unix epoch milliseconds from which the node is offered again.
    pub expires_at_ms: i64,
}

/// The shipped policy, parsed; a malformed seed is a build defect surfaced as a
/// typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_enrichment_claim_policy() -> Result<EnrichmentClaimPolicy, SettingsError> {
    Ok(serde_json::from_str(SEED_ENRICHMENT_CLAIM_POLICY)?)
}

/// All members or none: the free-check reads the same statement's snapshot as
/// the insert, and a row the caller itself already holds is renewed rather
/// than refused, so a caller that lost a response can take its unit back.
///
/// Counted by the rows it returns, which are this statement's own, not by the
/// connection's change counter.
///
/// The claim id is made inside the statement, `MATERIALIZED` so every member
/// shares one. No caller needs it back, so the statement returns the node ids
/// alone.
const CLAIM_UNIT_SQL: &str = "
WITH claim(id) AS MATERIALIZED (SELECT lower(hex(randomblob(16))))
INSERT INTO enrichment_claims
    (artifact_id, branch, node_id, claim_id, caller, claimed_at_ms, expires_at_ms)
SELECT ?1, ?2, m.value, claim.id, ?3, ?4, ?5 FROM claim, json_each(?6) AS m
 WHERE NOT EXISTS (
       SELECT 1 FROM enrichment_claims AS c, json_each(?6) AS h
        WHERE c.artifact_id = ?1 AND c.branch = ?2 AND c.node_id = h.value
          AND c.expires_at_ms > ?4 AND c.caller <> ?3)
ON CONFLICT(artifact_id, branch, node_id) DO UPDATE SET
    claim_id = excluded.claim_id, caller = excluded.caller,
    claimed_at_ms = excluded.claimed_at_ms, expires_at_ms = excluded.expires_at_ms
RETURNING node_id";

impl SettingsDb {
    /// Writes the shipped policy unless it was seeded before, so a user's edit
    /// or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_enrichment_claim_policy(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_enrichment_claim_policy()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: ENRICHMENT_CLAIM_POLICY_KEY.to_owned(),
                params: vec![
                    Value::Text(ENRICHMENT_CLAIM_POLICY_KEY.to_owned()),
                    Value::Text(value),
                    Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared claim policy; `None` when the row is absent, which a caller
    /// that must claim refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete policy
    /// (including a zero lease); driver failures otherwise.
    ///
    /// Budgeted, unlike [`SettingsDb::setting_get`]: it is read on every claim,
    /// beside rival callers' claim writes, and a busy refusal there is
    /// contention to wait out, not a fault.
    pub async fn enrichment_claim_policy(
        &self,
    ) -> Result<Option<EnrichmentClaimPolicy>, SettingsError> {
        let params = vec![Value::Text(ENRICHMENT_CLAIM_POLICY_KEY.to_owned())];
        let row = query_first_row_with_lock_retry_observed(
            || {
                self.conn()
                    .query("SELECT value FROM settings WHERE key = ?1", params.clone())
            },
            |_| std::future::ready(()),
            Some(&self.enrichment_claim_retry_counters),
        )
        .await?;
        row.map(|row| {
            let raw: String = row.get(0).seal()?;
            serde_json::from_str(&raw).map_err(|e| {
                SettingsError::CorruptRow(format!("settings `{ENRICHMENT_CLAIM_POLICY_KEY}`: {e}"))
            })
        })
        .transpose()
    }

    /// Declares the claim policy, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn enrichment_claim_policy_set(
        &self,
        policy: &EnrichmentClaimPolicy,
    ) -> Result<(), SettingsError> {
        self.setting_set(ENRICHMENT_CLAIM_POLICY_KEY, &serde_json::to_value(policy)?)
            .await
    }

    /// Claims every node of one unit for `caller` until `now_ms + lease_ms`, or
    /// none of them. Returns the expiry when claimed; `None` when any member is
    /// held unexpired by another caller, or `members` is empty.
    ///
    /// # Errors
    /// A lease past the clock's range ([`SettingsError::CorruptRow`]), JSON,
    /// or driver failures; [`SettingsError::LockRetryExhausted`] under a
    /// rival's held lock.
    pub async fn enrichment_claim_unit(
        &self,
        artifact_id: &str,
        branch: &str,
        caller: &ClaimCaller,
        members: &[String],
        now_ms: i64,
        lease_ms: NonZeroU64,
    ) -> Result<Option<i64>, SettingsError> {
        if members.is_empty() {
            return Ok(None);
        }
        let expires_at_ms = i64::try_from(lease_ms.get())
            .ok()
            .and_then(|lease| now_ms.checked_add(lease))
            .ok_or_else(|| {
                SettingsError::CorruptRow(format!(
                    "settings `{ENRICHMENT_CLAIM_POLICY_KEY}`: lease_ms {lease_ms} overflows the clock"
                ))
            })?;
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Text(caller.as_str().to_owned()),
            Value::Integer(now_ms),
            Value::Integer(expires_at_ms),
            Value::Text(serde_json::to_string(members)?),
        ];
        let claimed = count_returned_with_lock_retry_observed(
            || self.conn().query(CLAIM_UNIT_SQL, params.clone()),
            |_| std::future::ready(()),
            Some(&self.enrichment_claim_retry_counters),
        )
        .await?;
        Ok((usize::try_from(claimed).ok() == Some(members.len())).then_some(expires_at_ms))
    }

    /// The unexpired claim on `node_id` at `now_ms`, if any.
    ///
    /// # Errors
    /// Row reconstruction or driver failures.
    pub async fn enrichment_claim_holder(
        &self,
        artifact_id: &str,
        branch: &str,
        node_id: &str,
        now_ms: i64,
    ) -> Result<Option<EnrichmentClaim>, SettingsError> {
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Text(node_id.to_owned()),
            Value::Integer(now_ms),
        ];
        let row = query_first_row_with_lock_retry_observed(
            || {
                self.conn().query(
                    "SELECT node_id, caller, claim_id, claimed_at_ms, expires_at_ms
                       FROM enrichment_claims
                      WHERE artifact_id = ?1 AND branch = ?2 AND node_id = ?3
                        AND expires_at_ms > ?4",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
            Some(&self.enrichment_claim_retry_counters),
        )
        .await?;
        match row {
            Some(row) => Ok(Some(EnrichmentClaim {
                node_id: row.get(0).seal()?,
                caller: row.get(1).seal()?,
                claim_id: row.get(2).seal()?,
                claimed_at_ms: row.get(3).seal()?,
                expires_at_ms: row.get(4).seal()?,
            })),
            None => Ok(None),
        }
    }

    /// Releases the claim row on `node_id`: only `caller`'s when `Some`, any
    /// holder's when `None`. Returns whether a row went.
    ///
    /// # Errors
    /// Driver failures; [`SettingsError::LockRetryExhausted`] under a rival's
    /// held lock.
    pub async fn enrichment_claim_release(
        &self,
        artifact_id: &str,
        branch: &str,
        node_id: &str,
        caller: Option<&ClaimCaller>,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Text(node_id.to_owned()),
            caller.map_or(Value::Null, |c| Value::Text(c.as_str().to_owned())),
        ];
        let affected = count_returned_with_lock_retry_observed(
            || {
                self.conn().query(
                    "DELETE FROM enrichment_claims
                      WHERE artifact_id = ?1 AND branch = ?2 AND node_id = ?3
                        AND (?4 IS NULL OR caller = ?4)
                  RETURNING node_id",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
            Some(&self.enrichment_claim_retry_counters),
        )
        .await?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART: &str = "github.com/hylla-io/claim-fixture";
    const BR: &str = "main";

    fn lease(ms: u64) -> NonZeroU64 {
        NonZeroU64::new(ms).expect("non-zero")
    }

    fn caller(id: &str) -> ClaimCaller {
        ClaimCaller::new(id).expect("caller")
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    mod real_wait {
        use super::*;

        #[tokio::test]
        async fn claim_retry_snapshots_share_clones_isolate_opens_and_exclude_other_settings() {
            use crate::RetrySnapshot;
            use crate::retry::LOCK_RETRY_MAX_ATTEMPTS;

            // A rollback-journal file: the read leg below needs a rival's
            // EXCLUSIVE to refuse readers, and in the WAL every open sets no
            // writer refuses a reader.
            let (dir, db, independent) =
                crate::retry::contention::open_rollback_journal_pair().await;
            let path = dir.path().join("settings.db");
            let clone = db.clone();
            let me = caller("counter-control");
            let members = ids(&["n"]);
            db.enrichment_claim_unit(ART, BR, &me, &members, 0, lease(100))
                .await
                .unwrap()
                .unwrap();
            assert!(
                clone
                    .enrichment_claim_release(ART, BR, "n", Some(&me))
                    .await
                    .unwrap()
            );
            db.enrichment_claim_policy().await.unwrap();
            db.enrichment_claim_holder(ART, BR, "n", 0).await.unwrap();
            assert_eq!(db.lock_retry_snapshot(), RetrySnapshot::default());

            let rival = rusqlite::Connection::open(&path).unwrap();
            rival.execute_batch("BEGIN IMMEDIATE").unwrap();
            let err = clone
                .enrichment_claim_unit(ART, BR, &me, &members, 0, lease(100))
                .await
                .unwrap_err();
            assert!(matches!(err, SettingsError::LockRetryExhausted { .. }));
            let one = RetrySnapshot {
                lock_retries: u64::from(LOCK_RETRY_MAX_ATTEMPTS - 1),
                exhausted: 1,
                ..RetrySnapshot::default()
            };
            assert_eq!(db.lock_retry_snapshot(), one);
            assert_eq!(clone.lock_retry_snapshot(), one);
            assert_eq!(independent.lock_retry_snapshot(), RetrySnapshot::default());
            let err = db
                .enrichment_claim_release(ART, BR, "n", Some(&me))
                .await
                .unwrap_err();
            assert!(matches!(err, SettingsError::LockRetryExhausted { .. }));
            let writes = RetrySnapshot {
                lock_retries: one.lock_retries * 2,
                exhausted: 2,
                ..RetrySnapshot::default()
            };
            assert_eq!(db.lock_retry_snapshot(), writes);
            rival.execute_batch("ROLLBACK; BEGIN EXCLUSIVE").unwrap();
            assert!(matches!(
                db.enrichment_claim_policy().await.unwrap_err(),
                SettingsError::LockRetryExhausted { .. }
            ));
            assert!(matches!(
                db.enrichment_claim_holder(ART, BR, "n", 0)
                    .await
                    .unwrap_err(),
                SettingsError::LockRetryExhausted { .. }
            ));
            let all = RetrySnapshot {
                lock_retries: one.lock_retries * 4,
                exhausted: 4,
                ..RetrySnapshot::default()
            };
            assert_eq!(clone.lock_retry_snapshot(), all);
            rival.execute_batch("ROLLBACK").unwrap();
            db.setting_set("counter-control", &serde_json::json!(true))
                .await
                .unwrap();
            db.enrichment_claim_unit(ART, BR, &me, &members, 0, lease(100))
                .await
                .unwrap()
                .unwrap();
            assert!(
                clone
                    .enrichment_claim_release(ART, BR, "n", Some(&me))
                    .await
                    .unwrap()
            );
            assert_eq!(db.lock_retry_snapshot(), all);
            assert_eq!(independent.lock_retry_snapshot(), RetrySnapshot::default());
        }
    }

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_policy_and_reseed_keeps_a_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.enrichment_claim_policy().await.expect("read"), None);
        assert_eq!(
            db.seed_default_enrichment_claim_policy()
                .await
                .expect("seed"),
            1
        );
        assert_eq!(
            db.enrichment_claim_policy().await.expect("read"),
            Some(shipped_enrichment_claim_policy().expect("seed parses"))
        );
        assert!(
            db.setting_delete(ENRICHMENT_CLAIM_POLICY_KEY)
                .await
                .expect("remove")
        );
        db.seed_default_enrichment_claim_policy()
            .await
            .expect("reseed");
        assert_eq!(db.enrichment_claim_policy().await.expect("read"), None);
    }

    #[tokio::test]
    async fn a_zero_lease_is_corrupt_never_defaulted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            ENRICHMENT_CLAIM_POLICY_KEY,
            &serde_json::json!({"lease_ms": 0, "foreign_submit": false}),
        )
        .await
        .expect("write");
        let err = db.enrichment_claim_policy().await.expect_err("zero lease");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
    }

    #[test]
    fn a_blank_caller_is_refused() {
        assert_eq!(ClaimCaller::new("  "), Err(InvalidClaimCaller));
    }

    #[tokio::test]
    async fn a_held_member_blocks_the_whole_unit_until_expiry() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let a = caller("a");
        let b = caller("b");
        assert_eq!(
            db.enrichment_claim_unit(ART, BR, &a, &ids(&["n1"]), 1_000, lease(100))
                .await
                .expect("claim"),
            Some(1_100)
        );
        // `n2` is free but `n1` is A's: B gets neither.
        assert_eq!(
            db.enrichment_claim_unit(ART, BR, &b, &ids(&["n1", "n2"]), 1_050, lease(100))
                .await
                .expect("claim"),
            None
        );
        assert_eq!(
            db.enrichment_claim_holder(ART, BR, "n2", 1_050)
                .await
                .expect("read"),
            None,
            "a refused unit claims no member"
        );
        // At expiry the lapsed hold is taken over whole.
        assert_eq!(
            db.enrichment_claim_unit(ART, BR, &b, &ids(&["n1", "n2"]), 1_100, lease(100))
                .await
                .expect("claim"),
            Some(1_200)
        );
        let held = db
            .enrichment_claim_holder(ART, BR, "n1", 1_150)
            .await
            .expect("read")
            .expect("held");
        assert_eq!(held.caller, "b");
    }

    #[tokio::test]
    async fn at_expiry_the_holder_is_none() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let expires_at_ms = db
            .enrichment_claim_unit(ART, BR, &caller("a"), &ids(&["n1"]), 1_000, lease(100))
            .await
            .expect("claim")
            .expect("a free node is claimed");
        assert_eq!(expires_at_ms, 1_100);
        assert_eq!(
            db.enrichment_claim_holder(ART, BR, "n1", expires_at_ms - 1)
                .await
                .expect("read just before expiry")
                .map(|claim| claim.caller),
            Some("a".to_owned()),
            "the claim is still live just before expiry"
        );
        assert_eq!(
            db.enrichment_claim_holder(ART, BR, "n1", expires_at_ms)
                .await
                .expect("read at expiry"),
            None,
            "a claim is no longer held at its expiry instant"
        );
    }

    #[tokio::test]
    async fn the_holder_renews_its_own_claim() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let a = caller("a");
        db.enrichment_claim_unit(ART, BR, &a, &ids(&["n1"]), 0, lease(100))
            .await
            .expect("claim");
        assert_eq!(
            db.enrichment_claim_unit(ART, BR, &a, &ids(&["n1"]), 50, lease(100))
                .await
                .expect("renew"),
            Some(150)
        );
    }

    #[tokio::test]
    async fn release_is_scoped_to_the_named_caller() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let a = caller("a");
        db.enrichment_claim_unit(ART, BR, &a, &ids(&["n1"]), 0, lease(100))
            .await
            .expect("claim");
        assert!(
            !db.enrichment_claim_release(ART, BR, "n1", Some(&caller("b")))
                .await
                .expect("release")
        );
        assert!(
            db.enrichment_claim_release(ART, BR, "n1", Some(&a))
                .await
                .expect("release")
        );
        assert_eq!(
            db.enrichment_claim_holder(ART, BR, "n1", 1)
                .await
                .expect("read"),
            None
        );
    }

    #[tokio::test]
    async fn a_reopened_file_keeps_a_live_claim_and_re_offers_a_lapsed_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        {
            let db = SettingsDb::open(&path).await.expect("open");
            db.enrichment_claim_unit(ART, BR, &caller("a"), &ids(&["live"]), 0, lease(1_000))
                .await
                .expect("claim");
            db.enrichment_claim_unit(ART, BR, &caller("a"), &ids(&["lapsed"]), 0, lease(10))
                .await
                .expect("claim");
        }
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(
            db.enrichment_claim_holder(ART, BR, "live", 500)
                .await
                .expect("read")
                .map(|c| c.caller),
            Some("a".to_owned())
        );
        assert_eq!(
            db.enrichment_claim_unit(ART, BR, &caller("b"), &ids(&["live"]), 500, lease(10))
                .await
                .expect("claim"),
            None
        );
        assert_eq!(
            db.enrichment_claim_unit(ART, BR, &caller("b"), &ids(&["lapsed"]), 500, lease(10))
                .await
                .expect("claim"),
            Some(510)
        );
    }

    /// One claim, re-attempted while the shared budget reports contention.
    ///
    /// An exhausted budget is a DON'T KNOW, never a claim outcome: the claim is
    /// ONE autocommit statement, so exhaustion left no row behind and only a
    /// fresh attempt can learn who holds the node. A caller draining a frontier
    /// therefore re-attempts — which is why
    /// [`SettingsError::LockRetryExhausted`] is typed apart from
    /// [`SettingsError::Backend`] at all. The budget itself stays the shipped
    /// one; what the budget does when it runs out has its own tests in
    /// `retry`, and is not this test's subject.
    ///
    /// Bounded by the rival's remaining frontier: the rival completes a
    /// statement and releases on every node it takes, so one re-attempt per
    /// rival node is a ceiling a live race cannot reach, and a wedged lock
    /// still fails loud instead of spinning.
    async fn claim_once_decided(
        db: &SettingsDb,
        me: &ClaimCaller,
        node: &str,
        rival_frontier: usize,
    ) -> bool {
        let members = [node.to_owned()];
        for _ in 0..=rival_frontier {
            match db
                .enrichment_claim_unit(ART, BR, me, &members, 0, lease(1_000))
                .await
            {
                Ok(claimed) => return claimed.is_some(),
                Err(SettingsError::LockRetryExhausted { .. }) => {}
                Err(other) => panic!("claim {node}: {other:?}"),
            }
        }
        panic!("claim {node}: the rival never released the write lock");
    }

    /// Two handles on one file are two writers SQLite serializes; racing every
    /// node from both at once must still leave each node with one holder.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_handles_racing_one_frontier_never_share_a_node() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let first = SettingsDb::open(&path).await.expect("open");
        let second = SettingsDb::open(&path).await.expect("open");
        let nodes: Vec<String> = (0..40).map(|i| format!("n{i}")).collect();
        let race = |db: SettingsDb, who: &'static str, nodes: Vec<String>| {
            tokio::spawn(async move {
                let me = caller(who);
                let mut won = Vec::new();
                let rival_frontier = nodes.len();
                for n in nodes {
                    if claim_once_decided(&db, &me, &n, rival_frontier).await {
                        won.push(n);
                    }
                }
                won
            })
        };
        let (a, b) = tokio::join!(
            race(first, "a", nodes.clone()),
            race(second, "b", nodes.clone())
        );
        let (a, b) = (a.expect("task a"), b.expect("task b"));
        let mut all: Vec<String> = a.iter().chain(&b).cloned().collect();
        all.sort();
        let mut expected = nodes;
        expected.sort();
        assert_eq!(all, expected, "every node claimed exactly once");
    }

    /// Every member of one acquisition carries one claim id, and the next
    /// acquisition — a renewal included — carries a new one.
    #[tokio::test]
    async fn one_acquisition_shares_one_claim_id_and_the_next_mints_another() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let me = caller("a");
        let claim_ids = || async {
            let mut got = Vec::new();
            for node in ["x", "y"] {
                got.push(
                    db.enrichment_claim_holder(ART, BR, node, 0)
                        .await
                        .expect("holder")
                        .expect("held")
                        .claim_id,
                );
            }
            got
        };
        let members = ids(&["x", "y"]);
        let claim = || db.enrichment_claim_unit(ART, BR, &me, &members, 0, lease(60_000));
        claim().await.expect("claim").expect("claimed");
        let first = claim_ids().await;
        assert_eq!(first[0], first[1], "one acquisition, one id");
        assert_eq!(first[0].len(), 32);
        assert!(first[0].chars().all(|c| c.is_ascii_hexdigit()));
        claim().await.expect("renew").expect("renewed");
        let renewed = claim_ids().await;
        assert_eq!(renewed[0], renewed[1], "one acquisition, one id");
        assert_ne!(renewed[0], first[0], "a renewal is a new acquisition");
    }

    /// One handle serving many callers at once, as an MCP server does: every
    /// claim of a free node and every release of a held one is reported as
    /// done, whatever the other callers' statements changed meanwhile.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_handle_shared_by_concurrent_callers_reports_each_write_as_its_own() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut tasks = Vec::new();
        for task in 0..4 {
            let d = db.clone();
            tasks.push(tokio::spawn(async move {
                let me = caller(&format!("c{task}"));
                for i in 0..400 {
                    let node = format!("t{task}-{i}");
                    let members = vec![node.clone(), format!("{node}-b")];
                    let claimed = d
                        .enrichment_claim_unit(ART, BR, &me, &members, 0, lease(60_000))
                        .await
                        .expect("claim");
                    assert!(claimed.is_some(), "a free unit's claim read as refused");
                    assert!(
                        d.enrichment_claim_release(ART, BR, &node, Some(&me))
                            .await
                            .expect("release"),
                        "a held node's release read as nothing released"
                    );
                    // Changes nothing, so the connection's count reads zero.
                    assert!(
                        !d.enrichment_claim_release(ART, BR, "never-claimed", None)
                            .await
                            .expect("release"),
                        "a release of a node nobody holds read as done"
                    );
                }
            }));
        }
        for t in tasks {
            t.await.expect("join");
        }
    }
}
