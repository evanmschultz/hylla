//! Shared repo helpers: RFC 3339 timestamps + the cursor-drain read primitive.

use std::future::Future;

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::SettingsError;
use crate::db::{Connection, Row, Value};
use crate::retry::query_rows_with_lock_retry;

/// Current UTC time formatted RFC 3339: the on-disk form of every
/// `updated_at`/`created_at` column. The text is not ordered: compare two
/// stored times through [`rfc3339_instant`].
pub(crate) fn now_rfc3339() -> Result<String, SettingsError> {
    format_rfc3339(OffsetDateTime::now_utc())
}

/// RFC 3339 form of `at`, through the same formatter the write path uses so a
/// stamp read back out of a row and one written into one cannot differ in shape.
pub(crate) fn format_rfc3339(at: OffsetDateTime) -> Result<String, SettingsError> {
    at.format(&Rfc3339).map_err(SettingsError::time_format)
}

/// The instant a stored RFC 3339 time names, or `None` when it does not parse.
///
/// Stored times are compared through this, never as text: the formatter cuts
/// trailing zeros from the fraction of a second, so `…00Z`, `…00.12345Z` and
/// `…00.123457Z` are all written and their text order is not their time order.
/// `None` orders before every instant, so a time that does not parse never
/// wins a pick of the latest.
#[must_use]
pub fn rfc3339_instant(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw, &Rfc3339).ok()
}

/// Parses a stored RFC 3339 timestamp back to [`OffsetDateTime`].
pub(crate) fn parse_rfc3339(raw: &str) -> Result<OffsetDateTime, SettingsError> {
    OffsetDateTime::parse(raw, &Rfc3339).map_err(SettingsError::time_parse)
}

/// The result of a list read: the rows plus whether an explicit `limit`
/// truncated the full set.
///
/// NO SILENT CAPS: a default (limit-less) list drains the
/// cursor fully and always reports `truncated = false`; an explicit `limit`
/// is the ONLY thing that may truncate, and when it does `truncated = true`
/// tells the caller more rows exist. The flag is never silently swallowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing<T> {
    /// The rows returned, in `ORDER BY` order, honoring any `limit`.
    pub items: Vec<T>,
    /// `true` iff an explicit `limit` cut off rows that otherwise exist.
    /// Always `false` for a limit-less (fully drained) read.
    pub truncated: bool,
}

/// Runs a list `SELECT`, cursor-draining every row (limit-less) or fetching
/// `limit + 1` and reporting truncation (explicit limit).
///
/// `base_sql` MUST end after its `ORDER BY`; this appends the `LIMIT` clause.
/// It must only read: it runs on the handle's query-only reader, which
/// refuses a write. `row_to` reconstructs one domain value per row.
///
/// The statement rides the shared write budget
/// ([`query_rows_with_lock_retry`]): every list surface in this crate races
/// another handle's commit on the same file, and a busy that clears must reach
/// the caller as an exhausted budget rather than as a server fault.
///
/// # Errors
/// [`SettingsError::LockRetryExhausted`] when contention outlasts the budget,
/// driver failures, or any `row_to` reconstruction error.
pub(crate) async fn list_drained<T, F>(
    conn: &Connection,
    base_sql: &str,
    limit: Option<usize>,
    row_to: F,
) -> Result<Listing<T>, SettingsError>
where
    F: FnMut(&Row) -> Result<T, SettingsError>,
{
    list_drained_params(conn, base_sql, Vec::new(), limit, row_to).await
}

/// [`list_drained`] over a `WHERE`-bearing statement.
///
/// `params` bind `?1..?n` in order and the appended `LIMIT` takes `?n+1`, so a
/// narrowing predicate stays a BOUND parameter — the alternative is formatting a
/// value into the statement, and a reader cannot tell a constant embedded that
/// way from caller input.
///
/// # Errors
/// As [`list_drained`].
pub(crate) async fn list_drained_params<T, F>(
    conn: &Connection,
    base_sql: &str,
    params: Vec<Value>,
    limit: Option<usize>,
    row_to: F,
) -> Result<Listing<T>, SettingsError>
where
    F: FnMut(&Row) -> Result<T, SettingsError>,
{
    list_drained_with_retry_observer(conn, base_sql, params, limit, row_to, |_| {
        std::future::ready(())
    })
    .await
}

/// [`list_drained`] with the executor's retry decisions made observable.
///
/// The observer is the only way to ORDER a rival's release against the budget:
/// a release timed off the wall clock cannot distinguish a read that met the
/// lock and recovered from one that answered before the lock ever landed, so it
/// is no oracle for this seam. Production keeps the no-op — the plumbing adds no
/// behaviour.
async fn list_drained_with_retry_observer<T, F, OnRetry, RetryFuture>(
    conn: &Connection,
    base_sql: &str,
    params: Vec<Value>,
    limit: Option<usize>,
    mut row_to: F,
    on_retry: OnRetry,
) -> Result<Listing<T>, SettingsError>
where
    F: FnMut(&Row) -> Result<T, SettingsError>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    match limit {
        // Explicit limit: fetch one extra row purely as a truncation probe;
        // if it materializes, real rows were cut off — report it and drop the
        // probe so `items.len() == limit`.
        Some(n) => {
            let probe = n.saturating_add(1);
            let sql = format!("{base_sql} LIMIT ?{}", params.len() + 1);
            let mut bound = params;
            bound.push(Value::Integer(probe as i64));
            let rows =
                query_rows_with_lock_retry(|| conn.read(&sql, bound.clone()), on_retry).await?;
            // The page is sized by the rows read, never by `limit`: a
            // caller-supplied `usize::MAX` must not become an allocation.
            let truncated = rows.len() > n;
            let items = rows
                .take(n)
                .map(|row| row_to(&row))
                .collect::<Result<_, _>>()?;
            Ok(Listing { items, truncated })
        }
        // No limit: every row the statement produced; truncation is impossible.
        None => {
            let rows = query_rows_with_lock_retry(|| conn.read(base_sql, params.clone()), on_retry)
                .await?;
            Ok(Listing {
                items: rows.map(|row| row_to(&row)).collect::<Result<_, _>>()?,
                truncated: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use crate::retry::LOCK_RETRY_MAX_ATTEMPTS;
    use crate::retry::contention::{
        hold_exclusive_lock_forever, open_rollback_journal_pair, release_write_lock,
    };
    use crate::{SettingsDb, SettingsError};

    /// Both drain arms — limit-less and explicit-limit — for the two tests
    /// below: they issue DIFFERENT statements, so evidence for one says nothing
    /// about the other. Neither test calls [`super::list_drained`] itself: the
    /// exhaustion sibling drives `harness_list`, the clears-inside test drives
    /// [`super::list_drained_with_retry_observer`].
    const LIMITS: [Option<usize>; 2] = [None, Some(1)];

    /// Gives the list something to return, so a read that answers rows is
    /// distinguishable from one that answers an empty set.
    async fn seed_profiles(holder: &SettingsDb) -> usize {
        holder
            .seed_default_harness_profiles()
            .await
            .expect("seed the default profiles")
            .inserted
            .len()
    }

    mod real_wait {
        use super::*;

        /// A rival's EXCLUSIVE lock outlasting the budget must reach a list caller
        /// as the typed exhausted budget.
        ///
        /// [`SettingsError::Backend`] is reserved for server faults, and the
        /// transports above this crate map it that way — the devserver answers 500
        /// — so a lock that merely clears would be reported as a broken settings
        /// database.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn list_reads_exhaust_the_shared_cap_under_a_held_exclusive_lock() {
            for limit in LIMITS {
                let (_dir, holder, contender) = open_rollback_journal_pair().await;
                seed_profiles(&holder).await;
                hold_exclusive_lock_forever(&holder).await;

                let outcome =
                    tokio::time::timeout(Duration::from_secs(5), contender.harness_list(limit))
                        .await
                        .unwrap_or_else(|_| panic!("{limit:?}: the contended list must not hang"));

                match outcome {
                    Err(SettingsError::LockRetryExhausted {
                        attempts,
                        primary_code,
                    }) => {
                        assert_eq!(
                            attempts, LOCK_RETRY_MAX_ATTEMPTS,
                            "{limit:?}: the shared cap"
                        );
                        assert!(
                            matches!(primary_code, 5 | 6),
                            "{limit:?}: exhaustion must report the busy/locked family, got {primary_code}"
                        );
                    }
                    Err(other) => panic!("{limit:?}: expected LockRetryExhausted, got {other:?}"),
                    Ok(listing) => panic!(
                        "{limit:?}: expected LockRetryExhausted, got {listing:?} out of a locked database"
                    ),
                }
            }
        }

        /// A REAL lock clearing INSIDE the budget yields the rows — the arm a
        /// classifier that never recovered would still fail, and the one the 500 in
        /// the gate's settings-harness run actually took.
        ///
        /// The rival is released from INSIDE `on_retry`, so the observed retry count
        /// is the oracle: rows alone are satisfied by a read that answered before the
        /// lock ever landed, which is exactly what an unbudgeted read would also
        /// produce whenever it won that race. Ordering the release by the budget
        /// removes the race instead of hoping to lose it.
        ///
        /// Driven at [`super::super::list_drained_with_retry_observer`] directly, because
        /// the observer stops at that crate-private seam and no public list surface
        /// can carry it. So nothing named below has executed clears-inside
        /// coverage: the sibling exhaustion test above holds `harness_list` alone
        /// to the budget, and the other seven callers — `lsp_list`, `prompt_list`,
        /// `routes_list`, `setting_list`, `skills_list`, `trust_list`,
        /// `workflow_list` — reach this budget only through the shared helper.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn list_reads_return_their_rows_once_a_real_lock_clears_inside_the_budget() {
            for limit in LIMITS {
                let (_dir, holder, contender) = open_rollback_journal_pair().await;
                let seeded = seed_profiles(&holder).await;
                assert!(seeded > 1, "the truncation arm needs more than one row");
                hold_exclusive_lock_forever(&holder).await;

                let retries = Cell::new(0_u32);
                let listing = tokio::time::timeout(
                    Duration::from_secs(5),
                    super::super::list_drained_with_retry_observer(
                        contender.conn(),
                        // The shape `harness_list` issues, narrowed to the one column
                        // this test reads back.
                        "SELECT name FROM harness_profiles ORDER BY name",
                        Vec::new(),
                        limit,
                        |row| Ok(row.get::<String>(0)?),
                        |attempt| {
                            retries.set(retries.get() + 1);
                            let holder = &holder;
                            // Only the FIRST: a second COMMIT on a connection whose
                            // transaction already closed is not a lock error, so the
                            // helper would panic and hide the count asserted below.
                            async move {
                                if attempt == 1 {
                                    release_write_lock(holder).await;
                                }
                            }
                        },
                    ),
                )
                .await
                .unwrap_or_else(|_| panic!("{limit:?}: the contended list must not hang"))
                .unwrap_or_else(|error| {
                    panic!("{limit:?}: a lock clearing inside the budget must list, got {error:?}")
                });

                assert!(
                    retries.get() >= 1,
                    "{limit:?}: the list answered without ever meeting the lock"
                );
                match limit {
                    None => {
                        assert_eq!(listing.items.len(), seeded, "{limit:?}: every seeded row");
                        assert!(!listing.truncated);
                    }
                    Some(n) => {
                        assert_eq!(listing.items.len(), n, "{limit:?}: the honored limit");
                        assert!(listing.truncated, "{limit:?}: cut rows must be reported");
                    }
                }
            }
        }
    }
}
