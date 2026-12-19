//! The `workflow_events` repo: the APPEND-ONLY workflow event log (WAVE2 W4).
//!
//! Storage half of the typed event taxonomy — this crate owns only the
//! primitive-column persistence (the typed [`hylla_workflow` envelope] maps to
//! and from an [`EventRow`]); it never interprets `name`/`scope` strings. The
//! contract that makes `id` a stable subscription CURSOR:
//!
//! - **Append-only.** [`SettingsDb::event_append`] issues INSERT exclusively —
//!   there is NO update/delete path. A duplicate `id` violates the PK and fails
//!   loud (a re-mint bug, never silently coalesced).
//! - **Monotonic ids.** Callers mint `id` as a monotonic UUIDv7 string, so
//!   lexicographic `id` order == emission order; [`SettingsDb::events_after`]
//!   streams strictly-later rows (`id > cursor`) in that order.
//! - **`"0"` = full replay.** Any real UUIDv7 sorts after the literal `"0"`, so
//!   `events_after(Some("0"), …)` (or `None`) returns the whole log — the input
//!   a pure fold (kanban board) replays to reproduce state exactly.
//!
//! [`hylla_workflow` envelope]: the `Event` type in the `hylla-workflow` crate.

use std::future::Future;

use serde_json::Value as Json;

use crate::db::{Row, Value};
use crate::retry::{execute_with_lock_retry, query_rows_with_lock_retry};
use crate::util::Listing;
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One `workflow_events` row — the primitive-column form of a workflow event
/// envelope. `scope`/`name` are opaque wire strings here; the `hylla-workflow`
/// crate owns their typed meaning. Nullable columns (`run_id`/`workflow`/
/// `step_key`) are `None` for run-scoped events with no step instance.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    /// Monotonic UUIDv7 string — primary key AND subscription cursor.
    pub id: String,
    /// Emission wall-clock (Unix milliseconds); denormalized from `id`'s
    /// timestamp prefix for cheap display without decoding the UUID.
    pub ts_ms: i64,
    /// Coarse event scope (denormalized filter index; single source = `name`).
    pub scope: String,
    /// Owning run id, if any.
    pub run_id: Option<String>,
    /// Owning workflow id, if any.
    pub workflow: Option<String>,
    /// `/`-joined step instance path, if the event targets a step.
    pub step_key: Option<String>,
    /// The event name (snake_case wire string; closed taxonomy in workflow).
    pub name: String,
    /// Arbitrary per-event JSON payload (DB-gated `CHECK(json_valid)`).
    pub payload: Json,
    /// Id of the logged event that caused this one. `None` = no recorded
    /// cause, which is also how a row written before the column existed reads.
    /// A cause that is not itself in the log is refused at append.
    pub caused_by: Option<String>,
}

impl SettingsDb {
    /// Appends one event row (INSERT-only; append-only log).
    ///
    /// # Errors
    /// JSON serialization or driver failures — including a PK collision on a
    /// duplicate `id` (surfaced loud as [`SettingsError::Backend`]; a re-minted
    /// id is a bug, never a silent no-op) or the `CHECK(json_valid)` guard.
    pub async fn event_append(&self, row: &EventRow) -> Result<(), SettingsError> {
        self.event_append_with_retry_observer(row, |_| std::future::ready(()))
            .await
    }

    async fn event_append_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        row: &EventRow,
        on_retry: OnRetry,
    ) -> Result<(), SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        let payload_text = serde_json::to_string(&row.payload)?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(row.id.clone()),
            Value::Integer(row.ts_ms),
            Value::Text(row.scope.clone()),
            opt_text(row.run_id.clone()),
            opt_text(row.workflow.clone()),
            opt_text(row.step_key.clone()),
            Value::Text(row.name.clone()),
            Value::Text(payload_text),
            opt_text(row.caused_by.clone()),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_events \
                     (id, ts_ms, scope, run_id, workflow, step_key, name, payload, caused_by) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params.clone(),
                )
            },
            on_retry,
        )
        .await?;
        Ok(())
    }

    /// Streams events with `id > after` (or from the very start when `after` is
    /// `None` or `"0"`), optionally scoped to one `run_id`, ordered by `id`
    /// (== emission order). Drains by default; an explicit limit truncates and
    /// reports it (no silent caps).
    ///
    /// The extra bound params rule out reusing the shared `list_drained` helper
    /// (which reserves `?1` for its own limit probe), so the drain + `limit + 1`
    /// truncation probe are inlined here with the same no-silent-cap semantics.
    /// What is NOT re-invented: the budget — the statement rides
    /// [`query_rows_with_lock_retry`], the same executor that helper uses,
    /// because the locks that still refuse a READ in WAL (see
    /// [`query_rows_with_lock_retry`]) answer with the busy/locked family too,
    /// and a lock that clears must reach a caller as an exhausted
    /// budget rather than as [`SettingsError::Backend`], which the devserver leg
    /// answers as a 500. (The tauri command flattens both variants to a `String`
    /// and `hylla-workflow` answers no status at all, so neither distinguishes
    /// them.) Nor the allocation guard — the page is sized by the rows read,
    /// never by `limit`, because an unvalidated `limit` reaches this arm from
    /// the transports above.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the budget,
    /// reconstruction, or driver failures.
    pub async fn events_after(
        &self,
        after: Option<&str>,
        run_id: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Listing<EventRow>, SettingsError> {
        self.events_after_with_retry_observer(after, run_id, limit, |_| std::future::ready(()))
            .await
    }

    /// [`SettingsDb::events_after`] with the executor's retry decisions made
    /// observable.
    ///
    /// The observer is the only way to ORDER a rival's release against the
    /// budget: a release timed off the wall clock cannot distinguish a read that
    /// met the lock and recovered from one that answered before the lock ever
    /// landed. Production keeps the no-op — the plumbing adds no behaviour.
    async fn events_after_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        after: Option<&str>,
        run_id: Option<&str>,
        limit: Option<usize>,
        on_retry: OnRetry,
    ) -> Result<Listing<EventRow>, SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        let mut sql = format!("SELECT {EVENT_COLUMNS} FROM workflow_events");
        let mut conds: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        if let Some(cursor) = after {
            params.push(Value::Text(cursor.to_string()));
            conds.push(format!("id > ?{}", params.len()));
        }
        if let Some(run) = run_id {
            params.push(Value::Text(run.to_string()));
            conds.push(format!("run_id = ?{}", params.len()));
        }
        if !conds.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conds.join(" AND "));
        }
        sql.push_str(" ORDER BY id");

        match limit {
            // Explicit limit: fetch one extra row as a truncation probe.
            Some(n) => {
                let probe = n.saturating_add(1);
                params.push(Value::Integer(probe as i64));
                sql.push_str(&format!(" LIMIT ?{}", params.len()));
                // Cloned per attempt: the executor re-issues the same statement,
                // so the bound values must outlive a single call.
                let rows = query_rows_with_lock_retry(
                    || self.conn().query(&sql, params.clone()),
                    on_retry,
                )
                .await?;
                let truncated = rows.len() > n;
                let items = rows
                    .take(n)
                    .map(|row| row_to_event(&row))
                    .collect::<Result<_, _>>()?;
                Ok(Listing { items, truncated })
            }
            // No limit: every row the statement produced; truncation is
            // impossible.
            None => {
                let rows = query_rows_with_lock_retry(
                    || self.conn().query(&sql, params.clone()),
                    on_retry,
                )
                .await?;
                Ok(Listing {
                    items: rows
                        .map(|row| row_to_event(&row))
                        .collect::<Result<_, _>>()?,
                    truncated: false,
                })
            }
        }
    }

    /// Every event whose recorded cause is `cause`, in id (== emission) order,
    /// drained whole. Answers from the `caused_by` column only: an event that
    /// merely followed `cause` in the log is not returned, because ordering is
    /// not causality.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the budget,
    /// reconstruction, or driver failures.
    pub async fn events_caused_by(&self, cause: &str) -> Result<Vec<EventRow>, SettingsError> {
        let sql =
            format!("SELECT {EVENT_COLUMNS} FROM workflow_events WHERE caused_by = ?1 ORDER BY id");
        let params = vec![Value::Text(cause.to_string())];
        let rows = query_rows_with_lock_retry(
            || self.conn().query(&sql, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        rows.map(|row| row_to_event(&row)).collect()
    }

    /// Every event of `run_id` at `step_key`, in id (== emission) order, drained whole: the
    /// rows [`SettingsDb::events_after`] gives for that run, less those of every other step and
    /// those with no step.
    ///
    /// The `(run_id, step_key, id)` index answers both filters and the order, so the read
    /// touches this step's rows alone, however long the run's log grows.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the budget,
    /// reconstruction, or driver failures.
    pub async fn events_of_step(
        &self,
        run_id: &str,
        step_key: &str,
    ) -> Result<Vec<EventRow>, SettingsError> {
        let sql = events_of_step_sql();
        let params = vec![
            Value::Text(run_id.to_string()),
            Value::Text(step_key.to_string()),
        ];
        let rows = query_rows_with_lock_retry(
            || self.conn().query(&sql, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        rows.map(|row| row_to_event(&row)).collect()
    }

    /// The newest (highest) id in the whole log, or `None` when the log is
    /// empty. The primary key's index answers it without a scan.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the budget,
    /// or driver failures.
    pub async fn event_last_id(&self) -> Result<Option<String>, SettingsError> {
        let mut rows = query_rows_with_lock_retry(
            || {
                self.conn()
                    .query("SELECT MAX(id) FROM workflow_events", Vec::new())
            },
            |_| std::future::ready(()),
        )
        .await?;
        match rows.next() {
            Some(row) => Ok(row.get(0).seal()?),
            None => Ok(None),
        }
    }

    /// The first event (lowest id) of `run_id` named `name` whose payload holds the JSON
    /// boolean `true` at its top-level `key`, or `None`.
    ///
    /// Only the boolean counts: a string `"true"` or an integer `1` is not the mark, so a
    /// payload a writer spelled loosely cannot pass for one. The key is matched through
    /// `json_each` as a bound value, never as a JSON path, so no key can name a nested field.
    /// The `(run_id, id)` index serves the run filter and the order.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the budget,
    /// reconstruction, or driver failures.
    pub async fn event_first_marked(
        &self,
        run_id: &str,
        name: &str,
        key: &str,
    ) -> Result<Option<MarkedEvent>, SettingsError> {
        let params = vec![
            Value::Text(run_id.to_string()),
            Value::Text(name.to_string()),
            Value::Text(key.to_string()),
        ];
        let mut rows = query_rows_with_lock_retry(
            || {
                self.conn().query(
                    "SELECT id, step_key FROM workflow_events \
                     WHERE run_id = ?1 AND name = ?2 \
                     AND EXISTS (SELECT 1 FROM json_each(payload) \
                                 WHERE key = ?3 AND type = 'true') \
                     ORDER BY id LIMIT 1",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        match rows.next() {
            Some(row) => Ok(Some(MarkedEvent {
                event_id: row.get(0).seal()?,
                step_key: row.get(1).seal()?,
            })),
            None => Ok(None),
        }
    }
}

/// One event found by [`SettingsDb::event_first_marked`]: its id and the step it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedEvent {
    /// The event's id.
    pub event_id: String,
    /// The step the event targets, when it targets one.
    pub step_key: Option<String>,
}

/// The full-column projection [`row_to_event`] decodes, positionally.
const EVENT_COLUMNS: &str =
    "id, ts_ms, scope, run_id, workflow, step_key, name, payload, caused_by";

/// The statement of [`SettingsDb::events_of_step`]: `?1` the run id, `?2` the step key.
fn events_of_step_sql() -> String {
    format!(
        "SELECT {EVENT_COLUMNS} FROM workflow_events \
         WHERE run_id = ?1 AND step_key = ?2 ORDER BY id"
    )
}

/// Nullable column binding — `None` must reach SQLite as NULL, never as an
/// empty string, or the cursor filters would match a row that has no run.
fn opt_text(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::Text)
}

/// Reconstructs an [`EventRow`] from a full-column row.
fn row_to_event(row: &Row) -> Result<EventRow, SettingsError> {
    let id: String = row.get(0).seal()?;
    let ts_ms: i64 = row.get(1).seal()?;
    let scope: String = row.get(2).seal()?;
    let run_id: Option<String> = row.get(3).seal()?;
    let workflow: Option<String> = row.get(4).seal()?;
    let step_key: Option<String> = row.get(5).seal()?;
    let name: String = row.get(6).seal()?;
    let payload_text: String = row.get(7).seal()?;
    let caused_by: Option<String> = row.get(8).seal()?;
    Ok(EventRow {
        id,
        ts_ms,
        scope,
        run_id,
        workflow,
        step_key,
        name,
        payload: serde_json::from_str(&payload_text)?,
        caused_by,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use std::cell::Cell;
    use std::time::Duration;

    use crate::retry::LOCK_RETRY_MAX_ATTEMPTS;
    use crate::retry::contention::{
        hold_exclusive_lock_forever, hold_write_lock_forever, open_contending_pair,
        open_rollback_journal_pair, release_write_lock,
    };

    /// Both [`SettingsDb::events_after`] arms: the limit probe makes them
    /// DIFFERENT statements, so evidence for one says nothing about the other.
    const LIMITS: [Option<usize>; 2] = [None, Some(1)];

    /// Gives the read something to return, so a page of rows is distinguishable
    /// from the empty set a refused statement would also produce.
    async fn seed_two(holder: &SettingsDb) {
        for id in ["a", "b"] {
            holder
                .event_append(&row(id, "r", "step_started"))
                .await
                .expect("seed");
        }
    }

    mod real_wait {
        use super::*;

        /// A contended `event_append` lands its row only BECAUSE it retried; the log
        /// is append-only, so a dropped lock error is a lost event.
        ///
        /// The holder is released from INSIDE `on_retry`, so the observed count is
        /// the oracle: a landed row alone is satisfied by an uncontended first try,
        /// which is what an unbudgeted path would also produce whenever the race is
        /// lost. Ordering the release by the budget removes the race entirely.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn event_append_retries_a_real_second_connection_lock() {
            let (_dir, holder, contender) = open_contending_pair().await;
            hold_write_lock_forever(&holder).await;

            let retries = std::cell::Cell::new(0_u32);
            contender
                .event_append_with_retry_observer(&row("e1", "r", "run_started"), |attempt| {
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
                .expect("a lock clearing inside the budget must land the event");

            assert_eq!(retries.get(), 1, "the append must really have met the lock");
            let log = holder
                .events_after(None, None, None)
                .await
                .expect("read back");
            assert_eq!(log.items.len(), 1);
        }

        /// A REAL lock clearing INSIDE the budget yields the page — the arm a
        /// classifier that never recovered would still fail.
        ///
        /// The rival is released from INSIDE `on_retry`, so the observed retry count
        /// is the oracle: a returned page alone is satisfied by a read that answered
        /// before the lock ever landed, which is exactly what an unbudgeted read
        /// would also produce whenever it won that race. Ordering the release by the
        /// budget removes the race instead of hoping to lose it.
        ///
        /// Driven at the crate-private observer seam because the observer stops
        /// there; the sibling exhaustion test holds the PUBLIC surface to the budget.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn events_after_returns_its_page_once_a_real_lock_clears_inside_the_budget() {
            for limit in LIMITS {
                let (_dir, holder, contender) = open_rollback_journal_pair().await;
                seed_two(&holder).await;
                hold_exclusive_lock_forever(&holder).await;

                let retries = Cell::new(0_u32);
                let listing = tokio::time::timeout(
                    Duration::from_secs(5),
                    contender.events_after_with_retry_observer(None, None, limit, |attempt| {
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
                    }),
                )
                .await
                .unwrap_or_else(|_| panic!("{limit:?}: the contended read must not hang"))
                .unwrap_or_else(|error| {
                    panic!(
                        "{limit:?}: a lock clearing inside the budget must answer, got {error:?}"
                    )
                });

                assert!(
                    retries.get() >= 1,
                    "{limit:?}: the read answered without ever meeting the lock"
                );
                let ids: Vec<_> = listing.items.iter().map(|e| e.id.as_str()).collect();
                match limit {
                    None => {
                        assert_eq!(ids, ["a", "b"], "{limit:?}: the whole drained log");
                        assert!(!listing.truncated);
                    }
                    Some(n) => {
                        assert_eq!(ids, ["a"], "{limit:?}: the honored limit, in id order");
                        assert_eq!(listing.items.len(), n);
                        assert!(listing.truncated, "{limit:?}: cut rows must be reported");
                    }
                }
            }
        }

        /// A rival's EXCLUSIVE lock outlasting the budget must reach an
        /// [`SettingsDb::events_after`] caller as the typed exhausted budget.
        ///
        /// [`SettingsError::Backend`] is reserved for server faults and the
        /// transports above map it that way — the devserver answers 500 — so a lock
        /// that merely clears would be reported as a broken settings database.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn events_after_exhausts_the_shared_cap_under_a_held_exclusive_lock() {
            for limit in LIMITS {
                let (_dir, holder, contender) = open_rollback_journal_pair().await;
                seed_two(&holder).await;
                hold_exclusive_lock_forever(&holder).await;

                let outcome = tokio::time::timeout(
                    Duration::from_secs(5),
                    contender.events_after(None, None, limit),
                )
                .await
                .unwrap_or_else(|_| panic!("{limit:?}: the contended read must not hang"));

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
    }

    fn row(id: &str, run: &str, name: &str) -> EventRow {
        EventRow {
            id: id.into(),
            ts_ms: 1,
            scope: "step".into(),
            run_id: Some(run.into()),
            workflow: Some("wf".into()),
            step_key: Some("s".into()),
            name: name.into(),
            payload: json!({}),
            caused_by: None,
        }
    }

    /// The join is the recorded column, never adjacency: `c` follows `a` in
    /// the log exactly as `b` does, yet only `b` names `a` as its cause.
    #[tokio::test]
    async fn events_caused_by_returns_the_recorded_join_not_log_neighbours() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.event_append(&row("a", "r", "human_gate_resumed"))
            .await
            .expect("cause");
        db.event_append(&row("b", "r", "audit_discrepancy"))
            .await
            .expect("neighbour");
        db.event_append(&EventRow {
            caused_by: Some("a".into()),
            ..row("c", "r", "step_started")
        })
        .await
        .expect("effect");

        let caused: Vec<_> = db
            .events_caused_by("a")
            .await
            .expect("query")
            .into_iter()
            .map(|e| (e.id, e.caused_by))
            .collect();
        assert_eq!(caused, [("c".to_string(), Some("a".to_string()))]);
        assert!(db.events_caused_by("b").await.expect("query").is_empty());

        let replayed = db.events_after(None, None, None).await.expect("replay");
        let causes: Vec<_> = replayed.items.iter().map(|e| e.caused_by.clone()).collect();
        assert_eq!(causes, [None, None, Some("a".to_string())]);
    }

    /// A cause that was never logged is refused at the write, so the join can
    /// never point at nothing.
    #[tokio::test]
    async fn a_cause_absent_from_the_log_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .event_append(&EventRow {
                caused_by: Some("never-logged".into()),
                ..row("x", "r", "step_started")
            })
            .await;
        assert!(matches!(err, Err(SettingsError::Backend(_))), "{err:?}");
        assert!(
            db.events_after(None, None, None)
                .await
                .expect("replay")
                .items
                .is_empty()
        );
    }

    /// Appends one event of run `run` named `name` with `payload` at step `step`.
    async fn append_marked(db: &SettingsDb, id: &str, run: &str, name: &str, payload: Json) {
        db.event_append(&EventRow {
            step_key: Some(format!("step-{id}")),
            payload,
            ..row(id, run, name)
        })
        .await
        .expect("append");
    }

    /// Only the JSON boolean `true` at the key marks a row: absent, `false`, the string
    /// `"true"` and the integer `1` do not, and another run's or another name's mark is
    /// not this run's.
    #[tokio::test]
    async fn event_first_marked_finds_only_the_boolean_mark_of_this_run_and_name() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let key = "end_unknown";
        append_marked(&db, "a", "r", "step_failed", json!({ "error": "x" })).await;
        append_marked(&db, "b", "r", "step_failed", json!({ key: false })).await;
        append_marked(&db, "c", "r", "step_failed", json!({ key: "true" })).await;
        append_marked(&db, "d", "r", "step_failed", json!({ key: 1 })).await;
        append_marked(&db, "e", "other", "step_failed", json!({ key: true })).await;
        append_marked(&db, "f", "r", "step_completed", json!({ key: true })).await;
        append_marked(
            &db,
            "g",
            "r",
            "step_failed",
            json!({ "nested": { key: true } }),
        )
        .await;
        assert_eq!(
            db.event_first_marked("r", "step_failed", key)
                .await
                .expect("read"),
            None,
            "no row of run r named step_failed holds the boolean mark at the top level"
        );

        append_marked(
            &db,
            "h",
            "r",
            "step_failed",
            json!({ "attempts": 1, key: true }),
        )
        .await;
        assert_eq!(
            db.event_first_marked("r", "step_failed", key)
                .await
                .expect("read"),
            Some(MarkedEvent {
                event_id: "h".into(),
                step_key: Some("step-h".into()),
            })
        );
    }

    /// Of two marked rows the earliest by id answers, not the first appended.
    #[tokio::test]
    async fn event_first_marked_returns_the_earliest_of_two() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        append_marked(&db, "c", "r", "step_failed", json!({ "end_unknown": true })).await;
        append_marked(&db, "b", "r", "step_failed", json!({ "end_unknown": true })).await;
        let found = db
            .event_first_marked("r", "step_failed", "end_unknown")
            .await
            .expect("read")
            .expect("a marked row");
        assert_eq!(found.event_id, "b");
    }

    /// Append + full-log replay from `"0"` returns every row in id order.
    #[tokio::test]
    async fn append_then_replay_from_zero() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for id in ["a", "b", "c"] {
            db.event_append(&row(id, "r", "step_started"))
                .await
                .expect("append");
        }
        let all = db
            .events_after(Some("0"), None, None)
            .await
            .expect("replay");
        let ids: Vec<_> = all.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(!all.truncated);
        // None cursor is equivalent to "0" (full log).
        let none = db.events_after(None, None, None).await.expect("none");
        assert_eq!(none.items, all.items);
    }

    /// A `limit` at the top of `usize` must answer the whole log, not abort the
    /// process: the devserver and the tauri settings command pass a
    /// caller-supplied `limit` through unvalidated, so
    /// `GET /workflow_events?limit=18446744073709551615` reaches this arm
    /// directly. Reserving the limit asks the allocator for a
    /// `usize::MAX`-element Vec and dies before a row is read — a capacity
    /// overflow, not a typed error any transport can map.
    ///
    /// The seed is larger than any page a reader might reserve for, so a bound
    /// applied to the LIMIT binding instead of to an allocation answers short.
    /// The length assertion fires first so a short answer localises to a count
    /// rather than to a vector diff.
    #[tokio::test]
    async fn events_after_with_a_saturating_limit_returns_the_whole_log() {
        const SEEDED: usize = 1026;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let seeded: Vec<String> = (0..SEEDED).map(|i| format!("e{i:07}")).collect();
        for id in &seeded {
            db.event_append(&row(id, "r", "step_started"))
                .await
                .expect("append");
        }
        let page = db
            .events_after(None, None, Some(usize::MAX))
            .await
            .expect("a saturating limit must answer, not abort");
        let ids: Vec<String> = page.items.iter().map(|e| e.id.clone()).collect();
        assert_eq!(
            ids.len(),
            seeded.len(),
            "every seeded row, none clamped away"
        );
        assert_eq!(ids, seeded, "every row, in id order");
    }

    /// The newest id is the highest in the log, whatever the order rows came in.
    #[tokio::test]
    async fn event_last_id_is_the_highest_id_in_the_log() {
        let cases: [(&str, &[&str], Option<&str>); 3] = [
            ("empty log", &[], None),
            ("one row", &["b"], Some("b")),
            ("rows out of order", &["b", "d", "a", "c"], Some("d")),
        ];
        for (case, ids, newest) in cases {
            let db = SettingsDb::open_in_memory().await.expect("open");
            for id in ids {
                db.event_append(&row(id, "r", "step_started"))
                    .await
                    .expect("append");
            }
            let got = db.event_last_id().await.expect("read the newest id");
            assert_eq!(got.as_deref(), newest, "{case}");
        }
    }

    /// `events_after(cursor)` is strictly monotonic (only rows past the cursor).
    #[tokio::test]
    async fn events_after_cursor_is_strict() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for id in ["a", "b", "c"] {
            db.event_append(&row(id, "r", "step_started"))
                .await
                .expect("append");
        }
        let tail = db.events_after(Some("a"), None, None).await.expect("tail");
        let ids: Vec<_> = tail.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["b", "c"]);
    }

    /// A duplicate id fails loud on the PK (append-only, never coalesced).
    #[tokio::test]
    async fn duplicate_id_rejected() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.event_append(&row("x", "r", "step_started"))
            .await
            .expect("first");
        let err = db.event_append(&row("x", "r", "step_started")).await;
        assert!(matches!(err, Err(SettingsError::Backend(_))));
    }

    /// Run filter isolates one run's stream; limit reports truncation.
    #[tokio::test]
    async fn run_filter_and_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.event_append(&row("a", "r1", "step_started"))
            .await
            .unwrap();
        db.event_append(&row("b", "r2", "step_started"))
            .await
            .unwrap();
        db.event_append(&row("c", "r1", "step_completed"))
            .await
            .unwrap();
        let r1 = db.events_after(None, Some("r1"), None).await.expect("r1");
        let ids: Vec<_> = r1.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"]);
        assert!(!r1.truncated);
        let capped = db.events_after(None, None, Some(2)).await.expect("cap");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);
    }

    /// Appends event `id` of run `run` at step `step` (`None`: a run-scoped event).
    async fn append_at(db: &SettingsDb, id: &str, run: &str, step: Option<&str>) {
        db.event_append(&EventRow {
            step_key: step.map(str::to_string),
            ..row(id, run, "step_started")
        })
        .await
        .expect("append");
    }

    /// Two runs and two steps, interleaved, plus a run-scoped event: the read returns exactly
    /// the events of one run at one step, in id order, and the same rows the run's whole log
    /// holds for that step. Appended out of id order, so an answer in insertion order fails.
    /// Fails if the read drops the run filter (`r2`'s `s` rows appear) or drops the step
    /// filter (`t` rows or the step-less row appear).
    #[tokio::test]
    async fn events_of_step_returns_only_that_run_and_step_in_log_order() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (id, run, step) in [
            ("e05", "r1", Some("s")),
            ("e01", "r1", Some("s")),
            ("e02", "r1", Some("t")),
            ("e03", "r2", Some("s")),
            ("e04", "r1", None),
            ("e06", "r2", Some("t")),
            ("e08", "r1", Some("t")),
            ("e07", "r1", Some("s")),
            ("e09", "r2", Some("s")),
        ] {
            append_at(&db, id, run, step).await;
        }

        let ids = |rows: &[EventRow]| rows.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        let of_step = db.events_of_step("r1", "s").await.expect("read");
        assert_eq!(ids(&of_step), ["e01", "e05", "e07"]);
        let whole = db.events_after(None, Some("r1"), None).await.expect("log");
        let filtered: Vec<EventRow> = whole
            .items
            .into_iter()
            .filter(|e| e.step_key.as_deref() == Some("s"))
            .collect();
        assert_eq!(
            of_step, filtered,
            "the same rows the whole log holds for the step"
        );

        assert_eq!(
            ids(&db.events_of_step("r2", "t").await.expect("read")),
            ["e06"]
        );
        assert_eq!(
            ids(&db.events_of_step("r2", "s").await.expect("read")),
            ["e03", "e09"]
        );
        let other_run = db.events_of_step("r3", "s").await.expect("read");
        assert!(other_run.is_empty(), "{other_run:?}");
        let other_step = db.events_of_step("r1", "u").await.expect("read");
        assert!(other_step.is_empty(), "{other_step:?}");
    }

    /// The read is a bounded lookup: SQLite answers it from the `(run_id, step_key, id)`
    /// index, with no scan of the run's other rows and no sort. Fails if the index is missing
    /// or the statement stops matching it (the plan names `idx_workflow_events_run` or a
    /// `SCAN`).
    #[tokio::test]
    async fn events_of_step_is_served_by_the_run_and_step_index() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sql = events_of_step_sql();
        let rows = db
            .conn()
            .query(
                &format!("EXPLAIN QUERY PLAN {sql}"),
                vec![Value::Text("r".into()), Value::Text("s".into())],
            )
            .await
            .expect("plan");
        let plan: Vec<String> = rows
            .map(|row| row.get::<String>(3).expect("detail"))
            .collect();
        assert_eq!(plan.len(), 1, "{plan:?}");
        assert!(
            plan[0].starts_with("SEARCH workflow_events USING INDEX idx_workflow_events_run_step"),
            "{plan:?}"
        );
        assert!(plan[0].contains("run_id=? AND step_key=?"), "{plan:?}");
    }
}
