//! The `usage_skills` repo: Hylla's harness usage-skill store.
//!
//! WHY it exists: `hylla skill install` renders the human onboarding skill (and, later, the
//! per-spawn agent-protocol skill) and persists the canonical editable copy HERE, keyed by
//! `name` (PK). The FE settings pane and the orch surface edit these rows; a spawned RunDir is
//! seeded from them (the harness-layer wiring). Content is OPAQUE markdown to this crate —
//! it is stored/round-tripped verbatim, never parsed.
//!
//! Keyed by `name` (PK), so [`SettingsDb::skills_set`] is an upsert. Mirrors the [`crate::lsp`]
//! repo idiom (`set`/`get`/`list`) — a byte-exact round-trip is the contract (acceptance e).

use std::future::Future;

use crate::db::{Row, Value};
use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One `usage_skills` row: a named, rendered usage skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSkill {
    /// Skill name (PK, e.g. `"onboarding"`). Stored VERBATIM — unlike the LSP language key this
    /// is a Hylla-internal identifier, not a cross-tool canonical token, so no case-folding.
    pub name: String,
    /// The rendered skill content (markdown). OPAQUE to this crate: stored + returned byte-exact,
    /// never interpreted (the renderer lives in `hylla-mcp`, above this layer).
    pub content: String,
}

impl SettingsDb {
    /// Upserts (on `name`) the rendered `content` for a usage skill, stamping `updated_at =
    /// now()`. Content is written VERBATIM (byte-exact round-trip, acceptance e).
    ///
    /// # Errors
    /// Timestamp-format or driver failures.
    pub async fn skills_set(&self, name: &str, content: &str) -> Result<(), SettingsError> {
        self.skills_set_with_retry_observer(name, content, |_| std::future::ready(()))
            .await
    }

    async fn skills_set_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        name: &str,
        content: &str,
        on_retry: OnRetry,
    ) -> Result<(), SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(name.to_string()),
            Value::Text(content.to_string()),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO usage_skills (name, content, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(name) DO UPDATE SET
                        content = excluded.content,
                        updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            on_retry,
        )
        .await?;
        Ok(())
    }

    /// Fetches the stored skill for `name`, or `None` when unregistered. `None` (not a typed
    /// miss) because a caller installing/refreshing a skill legitimately checks presence — there
    /// is no fail-loud "must exist" contract here (unlike the BYO-only LSP registry).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn skills_get(&self, name: &str) -> Result<Option<UsageSkill>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT name, content FROM usage_skills WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(row_to_skill(&row)?)),
            None => Ok(None),
        }
    }

    /// Lists stored skills ordered by `name`. Drains by default; an explicit limit truncates
    /// and reports it (no silent caps).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn skills_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<UsageSkill>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT name, content FROM usage_skills ORDER BY name",
            limit,
            row_to_skill,
        )
        .await
    }
}

/// Reconstructs a [`UsageSkill`] from a `(name, content)` row.
fn row_to_skill(row: &Row) -> Result<UsageSkill, SettingsError> {
    Ok(UsageSkill {
        name: row.get(0).seal()?,
        content: row.get(1).seal()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retry::contention::{
        hold_write_lock_forever, open_contending_pair, release_write_lock,
    };

    mod real_wait {
        use super::*;

        /// A contended `skills_set` lands its row only BECAUSE it retried.
        ///
        /// The holder is released from INSIDE `on_retry`, so the observed count is
        /// the oracle: a landed row alone is satisfied by an uncontended first try,
        /// which is what an unbudgeted path would also produce whenever the race is
        /// lost. Ordering the release by the budget removes the race entirely.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn skills_set_retries_a_real_second_connection_lock() {
            let (_dir, holder, contender) = open_contending_pair().await;
            hold_write_lock_forever(&holder).await;

            let retries = std::cell::Cell::new(0_u32);
            contender
                .skills_set_with_retry_observer("onboarding", "# body", |attempt| {
                    retries.set(retries.get() + 1);
                    let holder = &holder;
                    // Only the FIRST: a second COMMIT on a connection whose
                    // transaction already closed is not a lock error, so it would
                    // panic in the helper and hide the count this test asserts.
                    async move {
                        if attempt == 1 {
                            release_write_lock(holder).await;
                        }
                    }
                })
                .await
                .expect("a lock clearing inside the budget must land the row");

            assert_eq!(retries.get(), 1, "the write must really have met the lock");
            assert!(
                holder
                    .skills_get("onboarding")
                    .await
                    .expect("read back")
                    .is_some()
            );
        }
    }

    /// Acceptance (e): set then get returns the exact content, byte-for-byte (incl. markdown
    /// newlines / non-ASCII), proving the store is a faithful verbatim round-trip.
    #[tokio::test]
    async fn set_get_round_trip_is_byte_exact() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let content = "# Getting started with Hylla (generated)\n\n1. **Ingest** — …\nⓗ end\n";
        db.skills_set("onboarding", content).await.expect("set");
        let got = db
            .skills_get("onboarding")
            .await
            .expect("get")
            .expect("row");
        assert_eq!(got.name, "onboarding");
        assert_eq!(got.content, content, "content round-trips byte-exact");
    }

    /// Upsert overwrites the content for an existing name (a re-install replaces the row).
    #[tokio::test]
    async fn upsert_overwrites_content() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.skills_set("onboarding", "v1").await.expect("s1");
        db.skills_set("onboarding", "v2-updated").await.expect("s2");
        let got = db
            .skills_get("onboarding")
            .await
            .expect("get")
            .expect("row");
        assert_eq!(got.content, "v2-updated");
        assert_eq!(db.skills_list(None).await.expect("list").items.len(), 1);
    }

    /// An unregistered name is `None`, never a fabricated row.
    #[tokio::test]
    async fn unregistered_name_is_none() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.skills_get("absent").await.expect("get").is_none());
        assert!(db.skills_list(None).await.expect("list").items.is_empty());
    }

    /// List drains fully by default; an explicit limit truncates and reports it.
    #[tokio::test]
    async fn list_drain_vs_limit_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..4 {
            db.skills_set(&format!("skill{i}"), "body")
                .await
                .expect("set");
        }
        let all = db.skills_list(None).await.expect("all");
        assert_eq!(all.items.len(), 4);
        assert!(!all.truncated);
        let capped = db.skills_list(Some(2)).await.expect("capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);
    }
}
