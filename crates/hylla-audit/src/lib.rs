//! `audit.db` — the durable audit store: the tool-call audit
//! stream for every hylla-spawned agent. Ground truth for honesty checks —
//! a rundir transcript promotes here on run completion, then queried per
//! workflow / agent / run, and aged out by a settable retention window.
//!
//! Deliberately a *direct* SQLite client, NOT the corpus `Storage` trait:
//! audit.db is single-implementation, has no versioned-graph / time-travel
//! semantics, and shares none of the ChangeSet write model — reusing the port
//! would be ceremony YAGNI forbids. The path is resolved by
//! `hylla-config` (`hylla_config::DataDirs::audit_db`, sole path authority);
//! this crate is handed a concrete file path and owns only schema + typed
//! promote / query / gc over it.
//!
//! Layout:
//! - [`AuditDb::open`] opens/creates the file and migrates to
//!   [`SCHEMA_VERSION`] (future-version = fail-loud).
//! - [`AuditDb::promote`] verbatim-ingests one finished run + its tool-call
//!   stream + contributions in ONE transaction (row count == input length).
//! - Query reads are cursor-drained ([`Listing`], no silent caps):
//!   limit-less reads drain fully, an explicit `limit` reports truncation.
//! - [`AuditDb::gc`] prunes by retention window in bounded batches and REPORTS
//!   what it removed ([`GcReport`]), journaling each batch to `gc_log` — never
//!   a silent cap.
//!   [`AuditDb::gc_log`] reads the journal back.
//! - [`AuditDb::begin_model_call`] records one model call and its request body
//!   before the send; [`AuditDb::finish_model_call`] adds the outcome and the
//!   response body after it.
//! - [`AuditDb::gc_model_calls`] removes old model calls whole, then the
//!   bodies of the remaining old calls, by [`ModelCallRetention`], in bounded
//!   batches journalled to `gc_log` like [`AuditDb::gc`].
//! - This crate reads no clock: all timestamps (`*_ms`, `now_ms`) are
//!   caller-supplied, keeping tests deterministic and time policy external.

#[cfg(test)]
mod cost_measure;
mod error;
mod migrate;
mod model;

pub use error::{AuditError, BackendError};

use error::SealDriverError;
pub use migrate::SCHEMA_VERSION;
pub use model::{
    AdmissionLineage, AdmissionRecord, Contribution, GcPass, GcReport, LifecycleRun,
    LifecycleToolCall, Listing, LiveRunFinish, LiveRunStart, LiveToolCallFinish, LiveToolCallStart,
    ModelCallBodies, ModelCallBodiesRead, ModelCallEnd, ModelCallGcReport, ModelCallOutcome,
    ModelCallRecord, ModelCallRetention, ModelCallStart, ModelCallWrite, PromoteReport, Retention,
    RunLifecycle, RunMeta, ToolCallLifecycle, ToolCallRecord, WorkflowAudit,
};

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8Path;
pub use hylla_sqlite::LockPolicy;
use hylla_sqlite::contention::{Refusal, Stopped, retry_on_lock};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

/// Existing non-null columns encode a live run without schema growth.
const RUNNING_OUTCOME: &str = "running";
const RUNNING_USAGE_JSON: &str = "{}";
const RUNNING_TRANSCRIPT_XXH64: &str = "";

/// Existing non-null result columns encode durable pre-dispatch intent.
const PENDING_RESULT_DIGEST: &str = "";
const PENDING_RESULT_BYTES: i64 = -1;

/// A failure carried out of a turn. Private, so the seam's fault type never
/// becomes part of [`AuditError`]'s contract through a `From`.
struct Turn(AuditError);

impl From<hylla_sqlite::Fault> for Turn {
    fn from(fault: hylla_sqlite::Fault) -> Self {
        Self(AuditError::Backend(BackendError::new(fault)))
    }
}

/// Handle to an open `audit.db`. Cheap to [`Clone`]: clones share ONE
/// connection, on which one operation runs at a time, so it is freely shareable
/// across concurrent run completions.
///
/// A write is one `IMMEDIATE` transaction that begins and ends inside one
/// operation. Callers of one handle therefore take turns and never meet inside
/// a transaction; separately opened handles and other processes serialize on
/// SQLite's file lock, waiting within the DECLARED [`LockPolicy`]. Either way
/// the loser of a race runs after the winner committed and sees its rows.
#[derive(Clone)]
pub struct AuditDb {
    conn: hylla_sqlite::Conn,
    /// The file this handle opened, or `:memory:`, for contention errors.
    database: Arc<str>,
    /// The declared policy; `None` only in memory, where no rival can exist.
    policy: Option<LockPolicy>,
}

impl AuditDb {
    /// Opens (creating if absent) the `audit.db` at `path` and migrates it up to
    /// [`SCHEMA_VERSION`]. Idempotent across re-opens; a file newer than this
    /// build fails loudly ([`AuditError::UnsupportedSchemaVersion`]).
    ///
    /// Every operation on the handle, the migration included, waits out a
    /// rival connection's lock within `policy` — the host's `storage.write.*`
    /// declaration — and then fails loud as [`AuditError::LockContended`].
    ///
    /// # Errors
    /// Driver failures opening the file, [`AuditError::LockContended`], or any
    /// migration failure (including an unsupported on-disk schema version).
    pub async fn open(path: impl AsRef<Utf8Path>, policy: LockPolicy) -> Result<Self, AuditError> {
        let database: Arc<str> = path.as_ref().as_str().into();
        let path = path.as_ref().as_std_path().to_path_buf();
        let conn = hylla_sqlite::Conn::open(move || Connection::open(path))
            .await
            .seal()?;
        // After the open, which leaves every new connection waiting not at all.
        // Setting the wait takes no lock, so it needs no retry.
        let wait = policy.busy_timeout();
        conn.with_conn(move |conn| conn.busy_timeout(wait).map_err(hylla_sqlite::Fault::from))
            .await
            .seal()?;
        let db = Self {
            conn,
            database,
            policy: Some(policy),
        };
        // Several processes open this file at once whenever agents start
        // together, and each must wait out a rival's upgrade rather than be
        // refused by its lock. Each migration step commits with its version
        // stamp or rolls back, so a refused attempt resumes at a step boundary.
        // A file a newer build wrote is refused by the first read, before the
        // journal mode or anything else is written.
        db.with_conn(migrate::migrate_file).await?;
        Ok(db)
    }

    /// Opens a purely in-memory `audit.db` (test substrate; nothing survives
    /// drop). Runs the same migrations as [`AuditDb::open`].
    ///
    /// # Errors
    /// Driver or migration failures.
    pub async fn open_in_memory() -> Result<Self, AuditError> {
        let conn = hylla_sqlite::Conn::open(Connection::open_in_memory)
            .await
            .seal()?;
        let db = Self {
            conn,
            database: ":memory:".into(),
            policy: None,
        };
        db.with_conn(migrate::migrate).await?;
        Ok(db)
    }

    /// Runs `operation` on the connection once every earlier caller is done,
    /// again on fresh state while a rival's lock refuses it, within the
    /// declared policy.
    ///
    /// `operation` MUST be safe to run again whole: one transaction or one
    /// read.
    async fn with_conn<T, F>(&self, operation: F) -> Result<T, AuditError>
    where
        F: Fn(&mut Connection) -> Result<T, AuditError> + Send + Sync + 'static,
        T: Send + 'static,
    {
        let operation = Arc::new(operation);
        let attempt = || {
            let operation = Arc::clone(&operation);
            async move {
                self.conn
                    .with_conn(move |conn| operation(conn).map_err(Turn))
                    .await
                    .map_err(|Turn(error)| error)
            }
        };
        let lock_code = |error: &AuditError| match error {
            AuditError::Backend(backend) => backend.lock_code(),
            _ => None,
        };
        let classify = |error: &AuditError| {
            if lock_code(error).is_some() {
                Refusal::Lock
            } else {
                Refusal::Final
            }
        };
        match retry_on_lock(self.policy.as_ref(), classify, attempt).await {
            Ok(value) => Ok(value),
            Err(Stopped::Final(error) | Stopped::Undeclared(error)) => Err(error),
            Err(Stopped::Exhausted { attempts, last }) => {
                let Some(primary_code) = lock_code(&last) else {
                    unreachable!("only a lock refusal is retried to exhaustion: {last:?}")
                };
                Err(AuditError::LockContended {
                    database: self.database.to_string(),
                    attempts,
                    primary_code,
                })
            }
        }
    }

    /// Runs `operation` as ONE `IMMEDIATE` transaction: the write lock is taken
    /// before its first read, it commits when `operation` succeeds, and a
    /// refusal or failure rolls back everything it wrote. A rival's lock is
    /// waited out within the declared policy, re-running the whole transaction.
    async fn write<T, F>(&self, operation: F) -> Result<T, AuditError>
    where
        F: Fn(&Transaction<'_>) -> Result<T, AuditError> + Send + Sync + 'static,
        T: Send + 'static,
    {
        self.with_conn(move |conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .seal()?;
            let value = operation(&tx)?;
            tx.commit().seal()?;
            Ok(value)
        })
        .await
    }

    /// Durably starts one live MCP run before any tool dispatch. The inserted row
    /// uses the canonical running sentinel in existing columns; no schema change
    /// or post-hoc transcript is required to prove the session existed.
    ///
    /// # Errors
    /// Empty or duplicate `run_id`, or a backend failure. The existence probe and
    /// insert share one `IMMEDIATE` transaction.
    pub async fn start_live_run(&self, start: &LiveRunStart) -> Result<LifecycleRun, AuditError> {
        if start.run_id.trim().is_empty() {
            return Err(AuditError::EmptyRunId);
        }
        let start = start.clone();
        let started_at = stored_at(start.started_ms)?;
        self.write(move |tx| {
            if count_text(
                tx,
                "SELECT COUNT(*) FROM runs WHERE run_id = ?1",
                &start.run_id,
            )? > 0
            {
                return Err(AuditError::RunAlreadyExists {
                    run_id: start.run_id.clone(),
                });
            }
            tx.execute(
                "INSERT INTO runs (
                    run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
                    started_at, ended_at, outcome, usage_json, transcript_xxh64
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, ?11)",
                params![
                    start.run_id,
                    start.workflow_id,
                    start.agent_id,
                    start.run_kind,
                    start.step_key,
                    start.harness,
                    start.model,
                    started_at,
                    RUNNING_OUTCOME,
                    RUNNING_USAGE_JSON,
                    RUNNING_TRANSCRIPT_XXH64,
                ],
            )
            .seal()?;
            Ok(LifecycleRun {
                meta: running_meta(&start),
                lifecycle: RunLifecycle::Running,
            })
        })
        .await
    }

    /// Persists one pending tool intent before router dispatch and returns its
    /// transactionally allocated per-run sequence. Allocation is `MAX(seq) + 1`
    /// under `BEGIN IMMEDIATE`: independent file handles serialize before reading
    /// the maximum, so committed sequences are unique and gapless.
    ///
    /// # Errors
    /// Missing/non-running parent, exhausted `i64` sequence, or backend failure.
    pub async fn start_live_tool_call(
        &self,
        run_id: &str,
        start: &LiveToolCallStart,
    ) -> Result<LifecycleToolCall, AuditError> {
        let run_id = run_id.to_owned();
        let start = start.clone();
        let at = stored_at(start.ts_ms)?;
        self.write(move |tx| {
            require_running(tx, &run_id)?;
            let max_seq: Option<i64> = tx
                .query_row(
                    "SELECT MAX(seq) FROM tool_calls WHERE run_id = ?1",
                    [&run_id],
                    |row| row.get(0),
                )
                .seal()?;
            let seq = match max_seq {
                None => 0,
                Some(max) => max
                    .checked_add(1)
                    .ok_or_else(|| AuditError::SequenceExhausted {
                        run_id: run_id.clone(),
                    })?,
            };
            tx.execute(
                "INSERT INTO tool_calls (
                    run_id, seq, at, tool_name, args_json, result_digest, result_bytes, is_error
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                params![
                    run_id,
                    seq,
                    at,
                    start.tool_name,
                    start.args_json,
                    PENDING_RESULT_DIGEST,
                    PENDING_RESULT_BYTES,
                ],
            )
            .seal()?;
            Ok(LifecycleToolCall {
                record: ToolCallRecord {
                    seq,
                    ts_ms: start.ts_ms,
                    tool_name: start.tool_name.clone(),
                    args_json: start.args_json.clone(),
                    result_digest: PENDING_RESULT_DIGEST.to_owned(),
                    result_bytes: PENDING_RESULT_BYTES,
                    is_error: false,
                },
                lifecycle: ToolCallLifecycle::Pending,
            })
        })
        .await
    }

    /// Atomically replaces one pending call sentinel with the exact router result.
    /// The update is a single-winner compare-and-set; a concurrent second finisher
    /// receives [`AuditError::ToolCallNotPending`].
    ///
    /// # Errors
    /// Invalid result metadata, missing/non-running parent, missing/non-pending
    /// call, or backend failure.
    pub async fn finish_live_tool_call(
        &self,
        run_id: &str,
        seq: i64,
        finish: &LiveToolCallFinish,
    ) -> Result<LifecycleToolCall, AuditError> {
        validate_tool_call_finish(run_id, seq, finish)?;
        let run_id = run_id.to_owned();
        let finish = finish.clone();
        self.write(move |tx| {
            require_running(tx, &run_id)?;
            let changed = returned_rows(
                tx,
                "UPDATE tool_calls
                 SET result_digest = ?3, result_bytes = ?4, is_error = ?5
                 WHERE run_id = ?1 AND seq = ?2
                   AND result_digest = '' AND result_bytes = -1 AND is_error = 0
                 RETURNING 1",
                params![
                    run_id,
                    seq,
                    finish.result_digest,
                    finish.result_bytes,
                    finish.is_error,
                ],
            )?;
            if changed != 1 {
                if let Some(record) = read_tool_call(tx, &run_id, seq)? {
                    match classify_tool_call(&record)? {
                        ToolCallLifecycle::Finished => {
                            return Err(AuditError::ToolCallNotPending {
                                run_id: run_id.clone(),
                                seq,
                            });
                        }
                        ToolCallLifecycle::Pending => {
                            return Err(AuditError::corrupt_run(
                                &run_id,
                                format!(
                                    "has pending tool call {seq}, whose compare-and-set changed \
                                     zero rows"
                                ),
                            ));
                        }
                    }
                }
                return Err(AuditError::ToolCallNotFound {
                    run_id: run_id.clone(),
                    seq,
                });
            }
            let record = read_tool_call(tx, &run_id, seq)?
                .ok_or_else(|| AuditError::corrupt("updated tool call disappeared"))?;
            Ok(LifecycleToolCall {
                record,
                lifecycle: ToolCallLifecycle::Finished,
            })
        })
        .await
    }

    /// Atomically finishes a running session after every pending tool intent has
    /// an exact result. A concurrent call start and run finish serialize under
    /// the same file write lock: whichever commits first makes the loser fail
    /// loudly instead of losing audit evidence.
    ///
    /// # Errors
    /// Invalid terminal values, missing/non-running run, pending calls, or backend
    /// failure.
    pub async fn finish_live_run(
        &self,
        run_id: &str,
        finish: &LiveRunFinish,
    ) -> Result<LifecycleRun, AuditError> {
        let run_id = run_id.to_owned();
        let finish = finish.clone();
        let ended_at = stored_at(finish.ended_ms)?;
        self.write(move |tx| {
            let Some(mut run) = read_run(tx, &run_id)? else {
                return Err(AuditError::RunNotFound {
                    run_id: run_id.clone(),
                });
            };
            validate_run_finish(&run, &finish)?;
            if classify_run(&run)? != RunLifecycle::Running {
                return Err(AuditError::RunNotRunning {
                    run_id: run_id.clone(),
                });
            }
            let pending = pending_call_count_in_tx(tx, &run_id)?;
            if pending > 0 {
                return Err(AuditError::PendingToolCalls {
                    run_id: run_id.clone(),
                    count: pending,
                });
            }
            let changed = returned_rows(
                tx,
                "UPDATE runs
                 SET ended_at = ?2, outcome = ?3, usage_json = ?4, transcript_xxh64 = ?5
                 WHERE run_id = ?1 AND ended_at IS NULL
                   AND outcome = 'running' AND usage_json = '{}'
                   AND transcript_xxh64 = ''
                 RETURNING 1",
                params![
                    run_id,
                    ended_at,
                    finish.outcome,
                    finish.usage_json,
                    finish.transcript_xxh64,
                ],
            )?;
            if changed != 1 {
                return Err(AuditError::RunNotRunning {
                    run_id: run_id.clone(),
                });
            }
            run.ended_ms = Some(finish.ended_ms);
            run.outcome = finish.outcome.clone();
            run.usage_json = finish.usage_json.clone();
            run.transcript_xxh64 = finish.transcript_xxh64.clone();
            Ok(LifecycleRun {
                meta: run,
                lifecycle: RunLifecycle::Finished,
            })
        })
        .await
    }

    /// Closes every live run `agent_id` still holds open, with `finish`, for a caller that has
    /// just killed that agent's processes: a killed server cannot close its own run. A call it
    /// never answered ends as the promoted-orphan tuple, since no result exists to record.
    /// Returns the closed run ids.
    ///
    /// Only for an agent whose every process is gone: a live server's run would read as ended.
    ///
    /// # Errors
    /// Invalid terminal values, a malformed run row, or backend failure; nothing is written.
    pub async fn close_abandoned_live_runs(
        &self,
        agent_id: &str,
        finish: &LiveRunFinish,
    ) -> Result<Vec<String>, AuditError> {
        let agent_id = agent_id.to_owned();
        let finish = finish.clone();
        let ended_at = stored_at(finish.ended_ms)?;
        self.write(move |tx| {
            let open: Vec<String> = query_all(
                tx,
                "SELECT run_id FROM runs WHERE agent_id = ?1 AND ended_at IS NULL \
                 ORDER BY run_id",
                [&agent_id],
                |row| row.get(0),
            )?;
            let mut closed = Vec::new();
            for run_id in open {
                let run = read_run(tx, &run_id)?
                    .ok_or_else(|| AuditError::corrupt_run(&run_id, "disappeared"))?;
                if classify_run(&run)? != RunLifecycle::Running {
                    continue;
                }
                validate_run_finish(&run, &finish)?;
                tx.execute(
                    "UPDATE tool_calls SET result_bytes = 0
                     WHERE run_id = ?1 AND result_digest = '' AND result_bytes = -1 AND is_error = 0",
                    [&run_id],
                )
                .seal()?;
                let changed = returned_rows(
                    tx,
                    "UPDATE runs
                     SET ended_at = ?2, outcome = ?3, usage_json = ?4, transcript_xxh64 = ?5
                     WHERE run_id = ?1 AND ended_at IS NULL AND outcome = 'running'
                     RETURNING 1",
                    params![
                        run_id,
                        ended_at,
                        finish.outcome,
                        finish.usage_json,
                        finish.transcript_xxh64,
                    ],
                )?;
                if changed != 1 {
                    return Err(AuditError::corrupt_run(
                        &run_id,
                        format!("is running but changed {changed} rows on close"),
                    ));
                }
                closed.push(run_id);
            }
            Ok(closed)
        })
        .await
    }

    /// Records why a finished run is judged failed by its caller after the run itself
    /// ended well — an agent that exited cleanly without doing what it was spawned to do.
    /// Written once: a run that already carries a reason keeps it.
    ///
    /// # Errors
    /// [`AuditError::RunNotFound`] for an absent run; [`AuditError::InvalidRunCompletion`]
    /// for one still running or already carrying a reason; backend failure.
    pub async fn record_failure_detail(
        &self,
        run_id: &str,
        detail: &str,
    ) -> Result<(), AuditError> {
        let run_id = run_id.to_owned();
        let detail = detail.to_owned();
        self.write(move |tx| {
            let run = read_run(tx, &run_id)?.ok_or_else(|| AuditError::RunNotFound {
                run_id: run_id.clone(),
            })?;
            let refused = |reason: &str| AuditError::InvalidRunCompletion {
                run_id: run_id.clone(),
                reason: reason.to_owned(),
            };
            if run.ended_ms.is_none() {
                return Err(refused("the run has not ended"));
            }
            if run.failure_detail.is_some() {
                return Err(refused("the run already carries a failure detail"));
            }
            let changed = returned_rows(
                tx,
                "UPDATE runs SET failure_detail = ?2
                 WHERE run_id = ?1 AND ended_at IS NOT NULL AND failure_detail IS NULL
                 RETURNING 1",
                params![run_id, detail],
            )?;
            if changed != 1 {
                return Err(AuditError::corrupt_run(
                    &run_id,
                    format!("changed {changed} rows recording its failure detail"),
                ));
            }
            Ok(())
        })
        .await
    }

    /// Verbatim-ingests a completed run: its [`RunMeta`] row plus its full
    /// tool-call stream and per-agent contributions, all in ONE `IMMEDIATE`
    /// transaction. The returned [`PromoteReport`] counts equal the input slice
    /// lengths by construction (one INSERT per record), so verbatim ingest is
    /// self-verifying — no follow-up query needed.
    ///
    /// Re-promoting a `run_id` already present fails loud on the PK
    /// ([`AuditError::Backend`]); a run is promoted exactly once. Use
    /// [`AuditDb::promote_if_absent`] for the crash-retry path where a duplicate
    /// must be a no-op, not an error.
    ///
    /// Every [`Contribution::pct`] MUST be a FRACTION in `[0.0, 1.0]` (never a
    /// percent) — validated fail-loud BEFORE any write; an out-of-range value is
    /// rejected [`AuditError::PctOutOfRange`] and NOTHING is written.
    ///
    /// # Errors
    /// [`AuditError::EmptyRunId`] for an empty `run_id`;
    /// [`AuditError::PctOutOfRange`] for a `pct` outside `[0.0, 1.0]`; driver /
    /// constraint failures (rolled back — the whole promote is atomic).
    pub async fn promote(
        &self,
        run: &RunMeta,
        tool_calls: &[ToolCallRecord],
        contributions: &[Contribution],
    ) -> Result<PromoteReport, AuditError> {
        if run.run_id.trim().is_empty() {
            return Err(AuditError::EmptyRunId);
        }
        validate_completed_promotion(run, tool_calls)?;
        validate_contributions(contributions)?;

        let (run, tool_calls, contributions) =
            (run.clone(), tool_calls.to_vec(), contributions.to_vec());
        self.write(move |tx| {
            insert_run_atomic(tx, &run, &tool_calls, &contributions)?;
            Ok(PromoteReport {
                tool_calls_written: tool_calls.len(),
                contributions_written: contributions.len(),
            })
        })
        .await
    }

    /// Idempotent promote for the crash-retry path (W6a): a `run_id` already
    /// present is a NO-OP that returns its EXISTING durable row counts, never a
    /// PK failure. First promotion writes verbatim exactly like [`promote`];
    /// every re-promotion of the same `run_id` re-reports the already-written
    /// counts and touches nothing.
    ///
    /// Why a distinct entrypoint (not "promote that swallows dup"): the harness
    /// completion path writes a promotion-pending marker, promotes, then GCs the
    /// rundir; a crash between marker + clear re-drives promotion on the next
    /// startup, so THIS call must tolerate the already-promoted run — while the
    /// strict [`promote`] stays the exactly-once contract for first ingest.
    ///
    /// Concurrency (the crash-retry path is inherently racy — two run completions
    /// or a completion racing a startup recovery may drive the SAME `run_id` at
    /// once): the probe + insert run inside ONE `IMMEDIATE` transaction, which
    /// takes the file write lock up front. Callers of one handle take turns on
    /// its connection; other handles and processes wait on that lock within the
    /// declared [`LockPolicy`]. The loser runs after the winner committed, observes its
    /// row and no-ops — never a racing double insert.
    ///
    /// Fail-loud on divergence: if the `run_id` is already present but its stored
    /// `transcript_xxh64` differs from `run.transcript_xxh64`, the retry is NOT the
    /// same run (a `run_id` collision / divergent marker) — surfaced as
    /// [`AuditError::PromoteDivergence`] rather than silently reporting stale
    /// counts as if the caller's data had landed. A same-payload retry stays a
    /// no-op.
    ///
    /// [`promote`]: AuditDb::promote
    ///
    /// Every [`Contribution::pct`] MUST be a FRACTION in `[0.0, 1.0]` — validated
    /// fail-loud on the INPUT before any DB work (even the no-op path), so a
    /// malformed retry never silently reports the durable counts as if it were the
    /// same run.
    ///
    /// # Errors
    /// [`AuditError::EmptyRunId`] for an empty `run_id`;
    /// [`AuditError::PctOutOfRange`] for a `pct` outside `[0.0, 1.0]`;
    /// [`AuditError::PromoteDivergence`] on a same-`run_id` payload mismatch;
    /// driver failures (rolled back — the probe + insert are one transaction).
    pub async fn promote_if_absent(
        &self,
        run: &RunMeta,
        tool_calls: &[ToolCallRecord],
        contributions: &[Contribution],
    ) -> Result<PromoteReport, AuditError> {
        if run.run_id.trim().is_empty() {
            return Err(AuditError::EmptyRunId);
        }
        validate_completed_promotion(run, tool_calls)?;
        validate_contributions(contributions)?;

        let (run, tool_calls, contributions) =
            (run.clone(), tool_calls.to_vec(), contributions.to_vec());
        self.write(move |tx| {
            let already = count_text(
                tx,
                "SELECT COUNT(*) FROM runs WHERE run_id = ?1",
                &run.run_id,
            )?;
            if already > 0 {
                let stored_run = read_run(tx, &run.run_id)?
                    .ok_or_else(|| AuditError::corrupt("counted run disappeared"))?;
                if classify_run(&stored_run)? == RunLifecycle::Running {
                    return Err(AuditError::PromoteContainsPendingState {
                        run_id: run.run_id.clone(),
                        seq: None,
                    });
                }
                // Same run_id already durable: verify it is the SAME run before
                // reporting a no-op. A divergent transcript digest ⇒ id collision /
                // divergent marker — fail loud, never pass off stale counts as "landed".
                let stored_xxh64 = scalar_text(
                    tx,
                    "SELECT transcript_xxh64 FROM runs WHERE run_id = ?1",
                    &run.run_id,
                )?;
                if stored_xxh64 != run.transcript_xxh64 {
                    return Err(AuditError::PromoteDivergence {
                        run_id: run.run_id.clone(),
                        stored: stored_xxh64,
                        incoming: run.transcript_xxh64.clone(),
                    });
                }
                // No-op: report the counts already durable for this run so the caller
                // sees a stable, non-zero row count on every retry (never a dup write).
                let tool_calls_written = count_text(
                    tx,
                    "SELECT COUNT(*) FROM tool_calls WHERE run_id = ?1",
                    &run.run_id,
                )? as usize;
                let contributions_written = count_text(
                    tx,
                    "SELECT COUNT(*) FROM contributions WHERE run_id = ?1",
                    &run.run_id,
                )? as usize;
                return Ok(PromoteReport {
                    tool_calls_written,
                    contributions_written,
                });
            }

            insert_run_atomic(tx, &run, &tool_calls, &contributions)?;
            Ok(PromoteReport {
                tool_calls_written: tool_calls.len(),
                contributions_written: contributions.len(),
            })
        })
        .await
    }

    /// Fetches one run by `run_id`; miss = `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn run(&self, run_id: &str) -> Result<Option<RunMeta>, AuditError> {
        let run_id = run_id.to_owned();
        self.with_conn(move |conn| read_run(conn, &run_id)).await
    }

    /// Fetches and validates one run's typed live lifecycle; miss = `Ok(None)`.
    /// Mixed sentinel/terminal bytes are corruption, never silently coerced.
    ///
    /// # Errors
    /// Reconstruction, lifecycle-shape, or driver failures.
    pub async fn run_lifecycle(&self, run_id: &str) -> Result<Option<LifecycleRun>, AuditError> {
        let Some(meta) = self.run(run_id).await? else {
            return Ok(None);
        };
        let lifecycle = classify_run(&meta)?;
        Ok(Some(LifecycleRun { meta, lifecycle }))
    }

    /// Lists runs for a workflow, newest-started first, cursor-drained.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn runs_by_workflow(
        &self,
        workflow_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<RunMeta>, AuditError> {
        let sql = format!("{RUN_SELECT} WHERE workflow_id = ?1 ORDER BY started_at DESC, run_id");
        self.list(sql, workflow_id, limit, run_from_row).await
    }

    /// Lists the agent runs one WORKFLOW run spawned, oldest-started first,
    /// cursor-drained. A run of the same definition under another run id is not
    /// among them.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn runs_by_workflow_run(
        &self,
        workflow_run_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<RunMeta>, AuditError> {
        let sql = format!("{RUN_SELECT} WHERE workflow_run_id = ?1 ORDER BY started_at, run_id");
        self.list(sql, workflow_run_id, limit, run_from_row).await
    }

    /// Lists runs for an agent, newest-started first, cursor-drained.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn runs_by_agent(
        &self,
        agent_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<RunMeta>, AuditError> {
        let sql = format!("{RUN_SELECT} WHERE agent_id = ?1 ORDER BY started_at DESC, run_id");
        self.list(sql, agent_id, limit, run_from_row).await
    }

    /// Lists one run's tool-call stream in `seq` order, cursor-drained.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn tool_calls(
        &self,
        run_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<ToolCallRecord>, AuditError> {
        let sql = format!("{CALL_SELECT} WHERE run_id = ?1 ORDER BY seq");
        self.list(sql, run_id, limit, tool_call_from_row).await
    }

    /// Lists one run's calls with validated Pending/Finished states in `seq`
    /// order. Cursor/truncation semantics exactly match [`AuditDb::tool_calls`].
    ///
    /// # Errors
    /// Reconstruction, lifecycle-shape, or driver failures.
    pub async fn tool_call_lifecycles(
        &self,
        run_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<LifecycleToolCall>, AuditError> {
        let raw = self.tool_calls(run_id, limit).await?;
        let mut items = Vec::with_capacity(raw.items.len());
        for record in raw.items {
            let lifecycle = classify_tool_call(&record)?;
            items.push(LifecycleToolCall { record, lifecycle });
        }
        Ok(Listing {
            items,
            truncated: raw.truncated,
        })
    }

    /// Prunes runs older than `retention` (measured against caller-supplied
    /// `now_ms`) together with their tool calls and contributions, and workflow
    /// audit reports written before the same cutoff, then journals
    /// the pass to `gc_log`. Returns exactly what was removed ([`GcReport`]) —
    /// NO SILENT CAP. [`Retention::Forever`] prunes nothing but
    /// still writes a zero-count `gc_log` row (an auditable "kept all").
    ///
    /// This manual pass ages a closed run from its end and an open run from its
    /// newest tool call (or its start if it has no calls). It can prune an idle
    /// run whose server is still alive. The core timer uses [`Self::gc_scheduled`]
    /// instead and keeps every open run.
    ///
    /// The pass deletes in batches of at most [`GC_BATCH`] runs and
    /// [`GC_BATCH`] reports, each batch one `IMMEDIATE` transaction that also
    /// writes its own `gc_log` row, so a writer waits behind one batch, never
    /// the whole backlog, and every row removed is journalled with its batch. A
    /// pass whose backlog fits one batch writes one row.
    ///
    /// # Errors
    /// [`AuditError::Time`] for a `now_ms` outside the years 0000 to 9999;
    /// driver failures, which roll back the failing batch and leave the batches
    /// before it, each with its journal row.
    pub async fn gc(&self, retention: Retention, now_ms: i64) -> Result<GcReport, AuditError> {
        self.gc_in_batches(retention, now_ms, GC_BATCH, false).await
    }

    /// Runs scheduled retention without treating an idle, open run as abandoned.
    ///
    /// # Errors
    /// Returns the same timestamp and database errors as [`Self::gc`].
    pub async fn gc_scheduled(
        &self,
        retention: Retention,
        now_ms: i64,
    ) -> Result<GcReport, AuditError> {
        self.gc_in_batches(retention, now_ms, GC_BATCH, true).await
    }

    /// [`Self::gc`] in batches of at most `batch` runs and `batch` reports.
    async fn gc_in_batches(
        &self,
        retention: Retention,
        now_ms: i64,
        batch: usize,
        closed_only: bool,
    ) -> Result<GcReport, AuditError> {
        let now_at = stored_at(now_ms)?;
        let (label, cutoff) = match &retention {
            Retention::Window(w) => {
                let window_ms = window_ms(*w);
                (
                    format!("window_ms:{window_ms}"),
                    Some(cutoff_at(now_ms, window_ms)?),
                )
            }
            Retention::Forever => ("forever".to_owned(), None),
        };
        let mut scheduled_ids = if let (true, Some(cutoff)) = (closed_only, cutoff.clone()) {
            Some(
                self.with_conn(move |conn| {
                    query_all(
                        conn,
                        "SELECT run_id FROM runs WHERE ended_at < ?1 ORDER BY run_id",
                        [&cutoff],
                        |row| row.get::<_, String>(0),
                    )
                })
                .await?
                .into_iter(),
            )
        } else {
            None
        };
        let limit = i64::try_from(batch).unwrap_or(i64::MAX);
        let mut total = GcReport {
            pruned_runs: 0,
            pruned_calls: 0,
            pruned_workflow_audits: 0,
        };
        loop {
            let candidates = scheduled_ids
                .as_mut()
                .map(|ids| ids.by_ref().take(batch).collect::<Vec<_>>());
            let more_candidates = scheduled_ids.as_ref().is_some_and(|ids| ids.len() > 0);
            let (now_at, label, cutoff) = (now_at.clone(), label.clone(), cutoff.clone());
            let report = self
                .write(move |tx| {
                    let report = match &cutoff {
                        None => GcReport {
                            pruned_runs: 0,
                            pruned_calls: 0,
                            pruned_workflow_audits: 0,
                        },
                        Some(cutoff) => gc_batch(tx, cutoff, limit, candidates.as_deref())?,
                    };
                    tx.execute(
                        "INSERT INTO gc_log \
                         (at, retention, pruned_runs, pruned_calls, pruned_workflow_audits) \
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            now_at,
                            label,
                            report.pruned_runs as i64,
                            report.pruned_calls as i64,
                            report.pruned_workflow_audits as i64,
                        ],
                    )
                    .seal()?;
                    Ok(report)
                })
                .await?;
            total.pruned_runs += report.pruned_runs;
            total.pruned_calls += report.pruned_calls;
            total.pruned_workflow_audits += report.pruned_workflow_audits;
            let full = |n: u64| usize::try_from(n).is_ok_and(|n| n >= batch);
            let more_runs = if scheduled_ids.is_some() {
                more_candidates
            } else {
                full(report.pruned_runs)
            };
            if !more_runs && !full(report.pruned_workflow_audits) {
                return Ok(total);
            }
        }
    }

    /// Lists every retention pass `gc_log` journals, oldest first, cursor-drained.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn gc_log(&self, limit: Option<usize>) -> Result<Listing<GcPass>, AuditError> {
        self.with_conn(move |conn| {
            list_drained(
                conn,
                "SELECT at, retention, pruned_runs, pruned_calls, pruned_workflow_audits, \
                 compacted_model_calls, pruned_model_calls FROM gc_log ORDER BY gc_id",
                Vec::new(),
                limit,
                gc_pass_from_row,
            )
        })
        .await
    }

    /// Durably records ONE workflow's spawn lineage
    /// ([`AdmissionRecord`]). Fail-CLOSED:
    /// the existence probe and the INSERT share one `IMMEDIATE` transaction, and
    /// the statement is a plain `INSERT` (never `OR REPLACE`), so a replayed
    /// admission can NEVER rewrite the lineage or `capability_hash` already on
    /// disk. This path itself decodes no persisted column, so no stored content
    /// can surface through its errors.
    ///
    /// This write path applies no ceiling to `depth`: it binds the caller's
    /// `i64` as data, and a RECURSION ceiling would belong to the per-definition
    /// declaration, which has no field to carry one.
    ///
    /// # Errors
    /// [`AuditError::EmptyRunId`] on a blank `workflow_run_id`;
    /// [`AuditError::PaddedRunId`] on a padded one;
    /// [`AuditError::EmptyAdmissionScope`] on a blank `artifact_id` or `branch`
    /// (`snapshot` is `i64`, so blankness is unrepresentable);
    /// [`AuditError::RunAlreadyExists`] when that run identity is already admitted
    /// (the durable row is left untouched); backend failures otherwise, including
    /// the column's `json_valid(definition_ancestry)` CHECK.
    pub async fn record_admission(&self, admission: &AdmissionRecord) -> Result<(), AuditError> {
        if admission.workflow_run_id.trim().is_empty() {
            return Err(AuditError::EmptyRunId);
        }
        if admission.workflow_run_id.trim() != admission.workflow_run_id {
            return Err(AuditError::PaddedRunId {
                run_id: admission.workflow_run_id.clone(),
            });
        }
        for (column, value) in [
            ("artifact_id", &admission.artifact_id),
            ("branch", &admission.branch),
        ] {
            if value.trim().is_empty() {
                return Err(AuditError::EmptyAdmissionScope {
                    column: column.to_owned(),
                });
            }
        }
        let admission = admission.clone();
        let created_at = stored_at(admission.created_ms)?;
        self.write(move |tx| {
            if count_text(
                tx,
                "SELECT COUNT(*) FROM workflow_admissions WHERE workflow_run_id = ?1",
                &admission.workflow_run_id,
            )? > 0
            {
                // The refusal rolls back; the stored row is never touched.
                return Err(AuditError::RunAlreadyExists {
                    run_id: admission.workflow_run_id.clone(),
                });
            }
            tx.execute(
                "INSERT INTO workflow_admissions (
                    workflow_run_id, root_workflow_run_id, parent_workflow_run_id,
                    parent_agent_run_id, depth, definition_ancestry, capability_hash, created_at,
                    artifact_id, branch, snapshot
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    admission.workflow_run_id,
                    admission.root_workflow_run_id,
                    admission.parent_workflow_run_id,
                    admission.parent_agent_run_id,
                    admission.depth,
                    admission.definition_ancestry,
                    admission.capability_hash,
                    created_at,
                    admission.artifact_id,
                    admission.branch,
                    admission.snapshot,
                ],
            )
            .seal()?;
            Ok(())
        })
        .await
    }

    /// Reads the spawn lineage bound to `capability_hash` — the root, parents
    /// and definition ancestry a fresh child PROCESS recovers. What admit
    /// compares and on which arm: crates/hylla-runtime/src/admission.rs,
    /// `admit`'s docstring.
    ///
    /// Zero / one / many never guesses: the column has no `UNIQUE` constraint and
    /// no index, so a collision is representable and returns
    /// [`AdmissionLineage::Ambiguous`] carrying every colliding identity. Cursor
    /// is drained (no `LIMIT`), so ambiguity cannot hide behind a cap.
    ///
    /// # Errors
    /// Backend failures, or [`AuditError::CorruptRow`] — this crate is the sole
    /// writer of every column, so an unreadable row is real corruption.
    pub async fn admission_by_capability_hash(
        &self,
        capability_hash: &str,
    ) -> Result<AdmissionLineage, AuditError> {
        let capability_hash = capability_hash.to_owned();
        let mut found = self
            .with_conn(move |conn| {
                query_all(
                    conn,
                    &format!(
                        "{ADMISSION_SELECT} WHERE capability_hash = ?1 ORDER BY workflow_run_id"
                    ),
                    [&capability_hash],
                    admission_from_row,
                )
            })
            .await?;
        if found.len() > 1 {
            return Ok(AdmissionLineage::Ambiguous {
                workflow_run_ids: found.into_iter().map(|r| r.workflow_run_id).collect(),
            });
        }
        Ok(match found.pop() {
            Some(record) => AdmissionLineage::Unique(record),
            None => AdmissionLineage::Absent,
        })
    }

    /// The admission recorded for `workflow_run_id` — the parent a CHILD admission
    /// descends from, found by the run's own identity when no capability is
    /// presented. Miss = `Ok(None)`; the primary key makes MANY unrepresentable.
    ///
    /// # Errors
    /// Backend failures, or [`AuditError::CorruptRow`].
    pub async fn admission_by_run_id(
        &self,
        workflow_run_id: &str,
    ) -> Result<Option<AdmissionRecord>, AuditError> {
        let workflow_run_id = workflow_run_id.to_owned();
        self.with_conn(move |conn| {
            conn.query_row(
                &format!("{ADMISSION_SELECT} WHERE workflow_run_id = ?1"),
                [&workflow_run_id],
                admission_from_row,
            )
            .optional()
            .seal()
        })
        .await
    }

    /// Every admission descended from `root_workflow_run_id`, the root itself
    /// included, ordered by depth then id — the lineage as one query. Cursor is
    /// drained (no `LIMIT`), so a descendant cannot hide behind a cap.
    ///
    /// # Errors
    /// Backend failures, or [`AuditError::CorruptRow`].
    pub async fn admissions_under_root(
        &self,
        root_workflow_run_id: &str,
    ) -> Result<Vec<AdmissionRecord>, AuditError> {
        let root_workflow_run_id = root_workflow_run_id.to_owned();
        self.with_conn(move |conn| {
            query_all(
                conn,
                &format!(
                    "{ADMISSION_SELECT} WHERE root_workflow_run_id = ?1 \
                     ORDER BY depth, workflow_run_id"
                ),
                [&root_workflow_run_id],
                admission_from_row,
            )
        })
        .await
    }

    /// Every PERSISTED cell of one admission row as `(column, text)`, in the
    /// table's OWN column order — the columns `workflow_admissions` actually
    /// has, never a list a caller maintains alongside it.
    ///
    /// Exists for the secret-leak lock: a scan driven by a hand-written column
    /// list is blind to a column added later, so the very field that leaks a
    /// token can be the one nobody added to the scan. Reading the row's real
    /// shape back covers a new persisted field the moment it exists.
    ///
    /// Cells are rendered through [`Value`]'s `Debug`, so a NULL and a
    /// non-text column are still scannable text rather than silently skipped.
    ///
    /// Empty vec = no such run; the caller decides whether that is an error.
    ///
    /// # Errors
    /// Backend failures.
    pub async fn admission_cells(
        &self,
        workflow_run_id: &str,
    ) -> Result<Vec<(String, String)>, AuditError> {
        let workflow_run_id = workflow_run_id.to_owned();
        self.with_conn(move |conn| {
            let mut statement = conn
                .prepare("SELECT * FROM workflow_admissions WHERE workflow_run_id = ?1")
                .seal()?;
            let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
            let mut rows = statement.query([&workflow_run_id]).seal()?;
            let mut cells = Vec::new();
            while let Some(row) = rows.next().seal()? {
                for (index, column) in columns.iter().enumerate() {
                    let value: Value = row.get(index).seal()?;
                    cells.push((column.clone(), format!("{value:?}")));
                }
            }
            Ok(cells)
        })
        .await
    }

    /// Durably records ONE finished workflow run's audit report. A run is
    /// audited once: the existence probe and the INSERT share one `IMMEDIATE`
    /// transaction and the statement is a plain `INSERT`, so a second report can
    /// never replace the first.
    ///
    /// # Errors
    /// [`AuditError::EmptyRunId`] on a blank `workflow_run_id`;
    /// [`AuditError::PaddedRunId`] on a padded one; [`AuditError::EmptyWorkflowId`]
    /// on a blank `workflow_id`;
    /// [`AuditError::WorkflowAuditExists`] when the run already has a report
    /// (the stored row is left untouched); backend failures otherwise, including
    /// the column's `json_valid(report_json)` CHECK.
    pub async fn record_workflow_audit(&self, audit: &WorkflowAudit) -> Result<(), AuditError> {
        if audit.workflow_run_id.trim().is_empty() {
            return Err(AuditError::EmptyRunId);
        }
        if audit.workflow_run_id.trim() != audit.workflow_run_id {
            return Err(AuditError::PaddedRunId {
                run_id: audit.workflow_run_id.clone(),
            });
        }
        if audit.workflow_id.trim().is_empty() {
            return Err(AuditError::EmptyWorkflowId);
        }
        let audit = audit.clone();
        let created_at = stored_at(audit.created_ms)?;
        self.write(move |tx| {
            if count_text(
                tx,
                "SELECT COUNT(*) FROM workflow_audits WHERE workflow_run_id = ?1",
                &audit.workflow_run_id,
            )? > 0
            {
                // The refusal rolls back; the stored row is never touched.
                return Err(AuditError::WorkflowAuditExists {
                    workflow_run_id: audit.workflow_run_id.clone(),
                });
            }
            tx.execute(
                "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_at, report_json) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    audit.workflow_run_id,
                    audit.workflow_id,
                    created_at,
                    audit.report_json,
                ],
            )
            .seal()?;
            Ok(())
        })
        .await
    }

    /// The audit report recorded for `workflow_run_id`; miss = `Ok(None)`, which
    /// is also what a run still waiting at a gate reads as.
    ///
    /// # Errors
    /// Backend failures, or [`AuditError::CorruptRow`].
    pub async fn workflow_audit(
        &self,
        workflow_run_id: &str,
    ) -> Result<Option<WorkflowAudit>, AuditError> {
        let workflow_run_id = workflow_run_id.to_owned();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT workflow_run_id, workflow_id, created_at, report_json \
                 FROM workflow_audits WHERE workflow_run_id = ?1",
                [&workflow_run_id],
                |row| {
                    Ok(WorkflowAudit {
                        workflow_run_id: row.get(0)?,
                        workflow_id: row.get(1)?,
                        created_ms: ms_at(row, 2)?,
                        report_json: row.get(3)?,
                    })
                },
            )
            .optional()
            .seal()
        })
        .await
    }

    /// Durably records one model call before its request is sent: the
    /// metadata row as [`ModelCallOutcome::Pending`] and the request body, in
    /// ONE `IMMEDIATE` transaction. A call that never finishes still has this
    /// record.
    ///
    /// A replay with the same `call_id` and the same content joins, whatever
    /// the call has reached since; a replay with changed content is refused
    /// and the stored rows are left untouched.
    ///
    /// # Errors
    /// [`AuditError::BlankModelCallField`], [`AuditError::InvalidModelCall`] or
    /// [`AuditError::Time`] before any write; [`AuditError::ModelCallDivergence`]
    /// on a changed replay; backend failures otherwise.
    pub async fn begin_model_call(
        &self,
        start: &ModelCallStart,
    ) -> Result<ModelCallWrite, AuditError> {
        validate_model_call_start(start)?;
        let start = start.clone();
        let started_at = stored_at(start.started_ms)?;
        let request_bytes = body_bytes(&start.call_id, &start.request_body)?;
        self.write(move |tx| {
            if let Some(stored) = read_model_call(tx, &start.call_id)? {
                let bodies = read_model_call_bodies(tx, &start.call_id)?;
                let fields = start_divergence(&stored, bodies.as_ref(), &start, request_bytes);
                return joined_or_refused(&start.call_id, "begin", fields);
            }
            tx.execute(
                "INSERT INTO model_calls (
                    call_id, label, run_id, workflow_run_id, step_key, item_id, attempt, round,
                    provider, model, endpoint, started_at, outcome, request_bytes, request_xxh64
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    start.call_id,
                    start.label,
                    start.run_id,
                    start.workflow_run_id,
                    start.step_key,
                    start.item_id,
                    start.attempt,
                    start.round,
                    start.provider,
                    start.model,
                    start.endpoint,
                    started_at,
                    ModelCallOutcome::Pending.as_str(),
                    request_bytes,
                    start.request_xxh64,
                ],
            )
            .seal()?;
            tx.execute(
                "INSERT INTO model_call_bodies (call_id, request_body) VALUES (?1, ?2)",
                params![start.call_id, start.request_body],
            )
            .seal()?;
            Ok(ModelCallWrite::Written)
        })
        .await
    }

    /// Durably finishes one begun model call: its outcome, usage and cost on
    /// the metadata row and the response body beside the request body, in ONE
    /// `IMMEDIATE` transaction. `cost` is stored as given: `None` stays unknown.
    ///
    /// A replay on a finished call with the same content joins; one with
    /// changed content is refused and the stored rows are left untouched.
    ///
    /// A pending call whose bodies [`AuditDb::gc_model_calls`] already removed
    /// takes the end metadata, stores no response body, and stays compacted.
    ///
    /// # Errors
    /// [`AuditError::BlankModelCallField`], [`AuditError::InvalidModelCall`] or
    /// [`AuditError::Time`] before any write; [`AuditError::ModelCallNotFound`]
    /// for a call never begun or already removed by retention;
    /// [`AuditError::CorruptRow`] for a pending call that is not compacted,
    /// has no body row, and gets a response body;
    /// [`AuditError::InvalidModelCall`] for an end
    /// before the stored start or a `usage_json` that is not valid JSON;
    /// [`AuditError::ModelCallDivergence`] on a changed
    /// replay; backend failures otherwise.
    pub async fn finish_model_call(
        &self,
        call_id: &str,
        end: &ModelCallEnd,
    ) -> Result<ModelCallWrite, AuditError> {
        validate_model_call_end(call_id, end)?;
        let call_id = call_id.to_owned();
        let end = end.clone();
        let ended_at = stored_at(end.ended_ms)?;
        let response_bytes = end
            .response_body
            .as_deref()
            .map(|body| body_bytes(&call_id, body))
            .transpose()?;
        self.write(move |tx| {
            let Some(stored) = read_model_call(tx, &call_id)? else {
                return Err(AuditError::ModelCallNotFound {
                    call_id: call_id.clone(),
                });
            };
            if stored.outcome != ModelCallOutcome::Pending {
                let bodies = read_model_call_bodies(tx, &call_id)?;
                let fields = end_divergence(&stored, bodies.as_ref(), &end, response_bytes);
                return joined_or_refused(&call_id, "finish", fields);
            }
            if end.ended_ms < stored.started_ms {
                return Err(AuditError::InvalidModelCall {
                    call_id: call_id.clone(),
                    reason: "ended_ms precedes the stored started_ms".to_owned(),
                });
            }
            // Asked of SQLite's own `json_valid`, the column's CHECK, so a bad
            // usage text is a typed refusal and not a bare constraint failure.
            if let Some(usage) = &end.usage_json {
                let valid: bool = tx
                    .query_row("SELECT json_valid(?1)", [usage], |row| row.get(0))
                    .seal()?;
                if !valid {
                    return Err(AuditError::InvalidModelCall {
                        call_id: call_id.clone(),
                        reason: "usage_json is not valid JSON".to_owned(),
                    });
                }
            }
            let changed = returned_rows(
                tx,
                "UPDATE model_calls
                 SET ended_at = ?2, elapsed_ms = ?3, outcome = ?4, http_status = ?5,
                     error_detail = ?6, prompt_tokens = ?7, completion_tokens = ?8,
                     total_tokens = ?9, reasoning_tokens = ?10, cost = ?11, usage_json = ?12,
                     response_bytes = ?13, response_xxh64 = ?14
                 WHERE call_id = ?1 AND outcome = 'pending'
                 RETURNING 1",
                params![
                    call_id,
                    ended_at,
                    end.elapsed_ms,
                    end.outcome.as_str(),
                    end.http_status,
                    end.error_detail,
                    end.prompt_tokens,
                    end.completion_tokens,
                    end.total_tokens,
                    end.reasoning_tokens,
                    end.cost,
                    end.usage_json,
                    response_bytes,
                    end.response_xxh64,
                ],
            )?;
            if changed != 1 {
                return Err(AuditError::corrupt(format!(
                    "pending model call {call_id} changed {changed} rows on finish"
                )));
            }
            // A pending call compacted by retention is an abandoned request
            // whose bodies are gone: its end metadata is still recorded, its
            // response body is not, and it stays marked compacted.
            if stored.compacted_ms.is_some() {
                return Ok(ModelCallWrite::Written);
            }
            if let Some(body) = &end.response_body {
                let changed = returned_rows(
                    tx,
                    "UPDATE model_call_bodies SET response_body = ?2
                     WHERE call_id = ?1 AND response_body IS NULL
                     RETURNING 1",
                    params![call_id, body],
                )?;
                if changed != 1 {
                    return Err(AuditError::corrupt(format!(
                        "pending model call {call_id} has no body row to take its response"
                    )));
                }
            }
            Ok(ModelCallWrite::Written)
        })
        .await
    }

    /// Lists the model calls one run made, oldest-started first,
    /// cursor-drained. Metadata only: bodies are read one call at a time.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn model_calls_by_run(
        &self,
        run_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<ModelCallRecord>, AuditError> {
        let sql = format!("{MODEL_CALL_SELECT} WHERE run_id = ?1 ORDER BY started_at, call_id");
        self.list(sql, run_id, limit, model_call_from_row).await
    }

    /// Lists the model calls one WORKFLOW run made, oldest-started first,
    /// cursor-drained. Metadata only: bodies are read one call at a time.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn model_calls_by_workflow_run(
        &self,
        workflow_run_id: &str,
        limit: Option<usize>,
    ) -> Result<Listing<ModelCallRecord>, AuditError> {
        let sql =
            format!("{MODEL_CALL_SELECT} WHERE workflow_run_id = ?1 ORDER BY started_at, call_id");
        self.list(sql, workflow_run_id, limit, model_call_from_row)
            .await
    }

    /// The exact bodies one model call sent and received, or why there are
    /// none: removed by retention, or no such call.
    ///
    /// The call row and its bodies are read in one transaction, so a
    /// retention pass cannot fall between the two reads.
    ///
    /// # Errors
    /// [`AuditError::CorruptRow`] for a stored call that is not compacted
    /// but has no body row; reconstruction or backend failures otherwise.
    pub async fn model_call_bodies(
        &self,
        call_id: &str,
    ) -> Result<ModelCallBodiesRead, AuditError> {
        let call_id = call_id.to_owned();
        self.with_conn(move |conn| {
            let tx = conn.transaction().seal()?;
            let Some(record) = read_model_call(&tx, &call_id)? else {
                return Ok(ModelCallBodiesRead::NotFound);
            };
            if let Some(compacted_ms) = record.compacted_ms {
                return Ok(ModelCallBodiesRead::Compacted { compacted_ms });
            }
            match read_model_call_bodies(&tx, &call_id)? {
                Some(bodies) => Ok(ModelCallBodiesRead::Stored(bodies)),
                None => Err(AuditError::corrupt(format!(
                    "model call {call_id} is not compacted but has no body row"
                ))),
            }
        })
        .await
    }

    /// Applies `retention` to model calls, measured against the caller's
    /// `now_ms`: calls that started before the delete cutoff are removed
    /// whole, then calls that started before the compact cutoff lose their
    /// bodies and are marked compacted at `now_ms`. A call started exactly
    /// at a cutoff is kept. A pending call ages by its start like any other.
    ///
    /// The pass runs in batches of at most [`GC_BATCH`] calls removed and
    /// [`GC_BATCH`] calls compacted, each batch one `IMMEDIATE` transaction
    /// that also writes its own `gc_log` row with its exact counts, so a writer
    /// waits behind one batch, never the whole backlog. Compaction starts once
    /// no call is left to remove, so no call is counted both ways. A pass whose
    /// backlog fits one batch writes one row, also when nothing went. Runs, tool
    /// calls, workflow audits and admissions are not touched.
    ///
    /// # Errors
    /// [`AuditError::InvalidModelCallRetention`] or [`AuditError::Time`] before
    /// any write. The windows are compared in whole milliseconds, each held
    /// at `i64::MAX`, so two windows that both reach that bound are refused
    /// as equal. [`AuditError::CorruptRow`] when the body rows removed do not
    /// match the calls compacted; backend failures otherwise. A failure rolls
    /// back its batch and leaves the batches before it, each with its journal
    /// row.
    pub async fn gc_model_calls(
        &self,
        retention: ModelCallRetention,
        now_ms: i64,
    ) -> Result<ModelCallGcReport, AuditError> {
        self.gc_model_calls_in_batches(retention, now_ms, GC_BATCH)
            .await
    }

    /// [`Self::gc_model_calls`] in batches of at most `batch` calls each way.
    async fn gc_model_calls_in_batches(
        &self,
        retention: ModelCallRetention,
        now_ms: i64,
        batch: usize,
    ) -> Result<ModelCallGcReport, AuditError> {
        let compact_ms = window_ms(retention.compact_after);
        let delete_ms = retention.delete_after.map(window_ms);
        if compact_ms < 1 {
            return Err(AuditError::InvalidModelCallRetention {
                reason: "the compact window must be at least one millisecond".to_owned(),
            });
        }
        if let Some(delete_ms) = delete_ms
            && delete_ms <= compact_ms
        {
            return Err(AuditError::InvalidModelCallRetention {
                reason: format!(
                    "the delete window ({delete_ms} ms) must be longer than the compact \
                     window ({compact_ms} ms)"
                ),
            });
        }
        let now_at = stored_at(now_ms)?;
        let compact_cutoff = cutoff_at(now_ms, compact_ms)?;
        let delete_cutoff = delete_ms
            .map(|delete_ms| cutoff_at(now_ms, delete_ms))
            .transpose()?;
        let delete_label = match delete_ms {
            Some(delete_ms) => format!("delete_ms:{delete_ms}"),
            None => "delete:never".to_owned(),
        };
        let label = format!("model_calls compact_ms:{compact_ms} {delete_label}");
        let limit = i64::try_from(batch).unwrap_or(i64::MAX);
        let full = move |n: u64| usize::try_from(n).is_ok_and(|n| n >= batch);

        let mut total = ModelCallGcReport {
            compacted_model_calls: 0,
            pruned_model_calls: 0,
        };
        loop {
            let (now_at, label) = (now_at.clone(), label.clone());
            let (compact_cutoff, delete_cutoff) = (compact_cutoff.clone(), delete_cutoff.clone());
            let report = self
                .write(move |tx| {
                    let pruned_model_calls = match &delete_cutoff {
                        None => 0,
                        Some(cutoff) => {
                            let gone: Vec<String> = query_all(
                                tx,
                                "SELECT call_id FROM model_calls WHERE started_at < ?1 \
                                 ORDER BY started_at, call_id LIMIT ?2",
                                params![cutoff, limit],
                                |row| row.get(0),
                            )?;
                            for call_id in &gone {
                                tx.execute(
                                    "DELETE FROM model_call_bodies WHERE call_id = ?1",
                                    [call_id],
                                )
                                .seal()?;
                                tx.execute("DELETE FROM model_calls WHERE call_id = ?1", [call_id])
                                    .seal()?;
                            }
                            gone.len() as u64
                        }
                    };
                    let compacted_model_calls = if full(pruned_model_calls) {
                        0
                    } else {
                        compact_model_calls(tx, &compact_cutoff, &now_at, limit)?
                    };
                    tx.execute(
                        "INSERT INTO gc_log \
                         (at, retention, pruned_runs, pruned_calls, pruned_workflow_audits, \
                          compacted_model_calls, pruned_model_calls) \
                         VALUES (?1, ?2, 0, 0, 0, ?3, ?4)",
                        params![
                            now_at,
                            label,
                            compacted_model_calls as i64,
                            pruned_model_calls as i64,
                        ],
                    )
                    .seal()?;
                    Ok(ModelCallGcReport {
                        compacted_model_calls,
                        pruned_model_calls,
                    })
                })
                .await?;
            total.compacted_model_calls += report.compacted_model_calls;
            total.pruned_model_calls += report.pruned_model_calls;
            if !full(report.pruned_model_calls) && !full(report.compacted_model_calls) {
                return Ok(total);
            }
        }
    }

    /// One list read keyed on a single text value, on its own turn.
    async fn list<T: Send + 'static>(
        &self,
        base_sql: String,
        key: &str,
        limit: Option<usize>,
        row_to: fn(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Listing<T>, AuditError> {
        let key = Value::Text(key.to_owned());
        self.with_conn(move |conn| list_drained(conn, &base_sql, vec![key.clone()], limit, row_to))
            .await
    }

    /// The store's connection, held for as long as the guard lives (tests
    /// only): what a test arranges and inspects a store with.
    #[cfg(test)]
    pub(crate) async fn conn(&self) -> tokio::sync::MutexGuard<'_, Connection> {
        self.conn.raw().await
    }
}

/// The `workflow_admissions` column list, in [`admission_from_row`] order.
const ADMISSION_SELECT: &str = "SELECT workflow_run_id, root_workflow_run_id, \
     parent_workflow_run_id, parent_agent_run_id, depth, definition_ancestry, capability_hash, \
     created_at, artifact_id, branch, snapshot FROM workflow_admissions";

/// Decodes one [`ADMISSION_SELECT`] row.
fn admission_from_row(row: &Row<'_>) -> rusqlite::Result<AdmissionRecord> {
    Ok(AdmissionRecord {
        workflow_run_id: row.get(0)?,
        root_workflow_run_id: row.get(1)?,
        parent_workflow_run_id: row.get(2)?,
        parent_agent_run_id: row.get(3)?,
        depth: row.get(4)?,
        definition_ancestry: row.get(5)?,
        capability_hash: row.get(6)?,
        created_ms: ms_at(row, 7)?,
        artifact_id: row.get(8)?,
        branch: row.get(9)?,
        snapshot: row.get(10)?,
    })
}

/// Decodes one [`AuditDb::gc_log`] row. A negative count is a conversion
/// failure naming its column.
fn gc_pass_from_row(row: &Row<'_>) -> rusqlite::Result<GcPass> {
    let count = |idx: usize| -> rusqlite::Result<u64> {
        let stored: i64 = row.get(idx)?;
        u64::try_from(stored).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                idx,
                rusqlite::types::Type::Integer,
                Box::new(e),
            )
        })
    };
    Ok(GcPass {
        at_ms: ms_at(row, 0)?,
        retention: row.get(1)?,
        pruned_runs: count(2)?,
        pruned_calls: count(3)?,
        pruned_workflow_audits: count(4)?,
        compacted_model_calls: count(5)?,
        pruned_model_calls: count(6)?,
    })
}

/// The `runs` column list, in [`run_from_row`] order.
const RUN_SELECT: &str = "SELECT run_id, workflow_id, agent_id, run_kind, step_key, harness, \
     model, started_at, ended_at, outcome, usage_json, transcript_xxh64, \
     applied_deny_json, failure_detail, workflow_run_id, output_bytes FROM runs";

/// The `tool_calls` column list, in [`tool_call_from_row`] order.
const CALL_SELECT: &str = "SELECT seq, at, tool_name, args_json, result_digest, \
     result_bytes, is_error FROM tool_calls";

/// The `model_calls` column list, in [`model_call_from_row`] order.
const MODEL_CALL_SELECT: &str = "SELECT call_id, label, run_id, workflow_run_id, step_key, \
     item_id, attempt, round, provider, model, endpoint, started_at, ended_at, elapsed_ms, \
     outcome, http_status, error_detail, prompt_tokens, completion_tokens, total_tokens, \
     reasoning_tokens, cost, usage_json, request_bytes, response_bytes, request_xxh64, \
     response_xxh64, compacted_at FROM model_calls";

/// Decodes one [`MODEL_CALL_SELECT`] row. An outcome text no
/// [`ModelCallOutcome`] has is a conversion failure naming the column.
fn model_call_from_row(row: &Row<'_>) -> rusqlite::Result<ModelCallRecord> {
    let outcome: String = row.get(14)?;
    let outcome = ModelCallOutcome::from_stored(&outcome).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            14,
            rusqlite::types::Type::Text,
            format!("no model call outcome is stored as {outcome:?}").into(),
        )
    })?;
    Ok(ModelCallRecord {
        call_id: row.get(0)?,
        label: row.get(1)?,
        run_id: row.get(2)?,
        workflow_run_id: row.get(3)?,
        step_key: row.get(4)?,
        item_id: row.get(5)?,
        attempt: row.get(6)?,
        round: row.get(7)?,
        provider: row.get(8)?,
        model: row.get(9)?,
        endpoint: row.get(10)?,
        started_ms: ms_at(row, 11)?,
        ended_ms: ms_at_opt(row, 12)?,
        elapsed_ms: row.get(13)?,
        outcome,
        http_status: row.get(15)?,
        error_detail: row.get(16)?,
        prompt_tokens: row.get(17)?,
        completion_tokens: row.get(18)?,
        total_tokens: row.get(19)?,
        reasoning_tokens: row.get(20)?,
        cost: row.get(21)?,
        usage_json: row.get(22)?,
        request_bytes: row.get(23)?,
        response_bytes: row.get(24)?,
        request_xxh64: row.get(25)?,
        response_xxh64: row.get(26)?,
        compacted_ms: ms_at_opt(row, 27)?,
    })
}

/// Reads one model call's metadata. Inside a transaction the read holds its
/// write lock.
fn read_model_call(
    conn: &Connection,
    call_id: &str,
) -> Result<Option<ModelCallRecord>, AuditError> {
    conn.query_row(
        &format!("{MODEL_CALL_SELECT} WHERE call_id = ?1"),
        [call_id],
        model_call_from_row,
    )
    .optional()
    .seal()
}

/// Reads one model call's bodies, if they are stored.
fn read_model_call_bodies(
    conn: &Connection,
    call_id: &str,
) -> Result<Option<ModelCallBodies>, AuditError> {
    conn.query_row(
        "SELECT call_id, request_body, response_body FROM model_call_bodies WHERE call_id = ?1",
        [call_id],
        |row| {
            Ok(ModelCallBodies {
                call_id: row.get(0)?,
                request_body: row.get(1)?,
                response_body: row.get(2)?,
            })
        },
    )
    .optional()
    .seal()
}

/// A body's byte length as the `INTEGER` column stores it.
fn body_bytes(call_id: &str, body: &str) -> Result<i64, AuditError> {
    i64::try_from(body.len()).map_err(|_| AuditError::InvalidModelCall {
        call_id: call_id.to_owned(),
        reason: "a body is longer than the byte count column can hold".to_owned(),
    })
}

/// Refuses a begin whose required text is blank, whose optional identity is
/// `Some` but blank, or whose attempt or round is below 1.
fn validate_model_call_start(start: &ModelCallStart) -> Result<(), AuditError> {
    let blank = |field: &str| AuditError::BlankModelCallField {
        call_id: start.call_id.clone(),
        field: field.to_owned(),
    };
    for (field, value) in [
        ("call_id", &start.call_id),
        ("label", &start.label),
        ("provider", &start.provider),
        ("model", &start.model),
        ("endpoint", &start.endpoint),
        ("request_xxh64", &start.request_xxh64),
    ] {
        if value.trim().is_empty() {
            return Err(blank(field));
        }
    }
    for (field, value) in [
        ("run_id", &start.run_id),
        ("workflow_run_id", &start.workflow_run_id),
        ("step_key", &start.step_key),
        ("item_id", &start.item_id),
    ] {
        if value.as_deref().is_some_and(|v| v.trim().is_empty()) {
            return Err(blank(field));
        }
    }
    for (field, value) in [("attempt", start.attempt), ("round", start.round)] {
        if value.is_some_and(|n| n < 1) {
            return Err(AuditError::InvalidModelCall {
                call_id: start.call_id.clone(),
                reason: format!("{field} is 1-based and must be 1 or more"),
            });
        }
    }
    Ok(())
}

/// Refuses a finish that names no terminal outcome, carries a negative count,
/// a cost that is not a finite non-negative number, or a response body without
/// its digest (or the reverse).
fn validate_model_call_end(call_id: &str, end: &ModelCallEnd) -> Result<(), AuditError> {
    if call_id.trim().is_empty() {
        return Err(AuditError::BlankModelCallField {
            call_id: call_id.to_owned(),
            field: "call_id".to_owned(),
        });
    }
    let invalid = |reason: String| AuditError::InvalidModelCall {
        call_id: call_id.to_owned(),
        reason,
    };
    if end.outcome == ModelCallOutcome::Pending {
        return Err(invalid(
            "a finish names how the call ended; pending is not an end".to_owned(),
        ));
    }
    if end.elapsed_ms < 0 {
        return Err(invalid("elapsed_ms must be non-negative".to_owned()));
    }
    for (field, value) in [
        ("prompt_tokens", end.prompt_tokens),
        ("completion_tokens", end.completion_tokens),
        ("total_tokens", end.total_tokens),
        ("reasoning_tokens", end.reasoning_tokens),
    ] {
        if value.is_some_and(|n| n < 0) {
            return Err(invalid(format!("{field} must be non-negative")));
        }
    }
    // SQLite stores a NaN as NULL, which reads back as unknown: refused here so
    // a bad number can never pass for an unknown one.
    if end
        .cost
        .is_some_and(|cost| !cost.is_finite() || cost.is_sign_negative())
    {
        return Err(invalid(
            "cost must be a finite non-negative number, or None when unknown".to_owned(),
        ));
    }
    if end.response_body.is_some() != end.response_xxh64.is_some() {
        return Err(invalid(
            "response_body and response_xxh64 are both present or both absent".to_owned(),
        ));
    }
    if end
        .response_xxh64
        .as_deref()
        .is_some_and(|digest| digest.trim().is_empty())
    {
        return Err(AuditError::BlankModelCallField {
            call_id: call_id.to_owned(),
            field: "response_xxh64".to_owned(),
        });
    }
    Ok(())
}

/// The fields in which a replayed begin differs from the stored call. The
/// request body is compared only while it is stored; its size and digest
/// always are.
fn start_divergence(
    stored: &ModelCallRecord,
    bodies: Option<&ModelCallBodies>,
    start: &ModelCallStart,
    request_bytes: i64,
) -> Vec<String> {
    let mut fields = Vec::new();
    let mut check = |field: &str, same: bool| {
        if !same {
            fields.push(field.to_owned());
        }
    };
    check("label", stored.label == start.label);
    check("run_id", stored.run_id == start.run_id);
    check(
        "workflow_run_id",
        stored.workflow_run_id == start.workflow_run_id,
    );
    check("step_key", stored.step_key == start.step_key);
    check("item_id", stored.item_id == start.item_id);
    check("attempt", stored.attempt == start.attempt);
    check("round", stored.round == start.round);
    check("provider", stored.provider == start.provider);
    check("model", stored.model == start.model);
    check("endpoint", stored.endpoint == start.endpoint);
    check("started_ms", stored.started_ms == start.started_ms);
    check("request_bytes", stored.request_bytes == request_bytes);
    check("request_xxh64", stored.request_xxh64 == start.request_xxh64);
    if let Some(bodies) = bodies {
        check("request_body", bodies.request_body == start.request_body);
    }
    fields
}

/// The fields in which a replayed finish differs from the stored, finished
/// call. The response body is compared only while it is stored; its size and
/// digest always are.
fn end_divergence(
    stored: &ModelCallRecord,
    bodies: Option<&ModelCallBodies>,
    end: &ModelCallEnd,
    response_bytes: Option<i64>,
) -> Vec<String> {
    let mut fields = Vec::new();
    let mut check = |field: &str, same: bool| {
        if !same {
            fields.push(field.to_owned());
        }
    };
    check("ended_ms", stored.ended_ms == Some(end.ended_ms));
    check("elapsed_ms", stored.elapsed_ms == Some(end.elapsed_ms));
    check("outcome", stored.outcome == end.outcome);
    check("http_status", stored.http_status == end.http_status);
    check("error_detail", stored.error_detail == end.error_detail);
    check("prompt_tokens", stored.prompt_tokens == end.prompt_tokens);
    check(
        "completion_tokens",
        stored.completion_tokens == end.completion_tokens,
    );
    check("total_tokens", stored.total_tokens == end.total_tokens);
    check(
        "reasoning_tokens",
        stored.reasoning_tokens == end.reasoning_tokens,
    );
    check("cost", stored.cost == end.cost);
    check("usage_json", stored.usage_json == end.usage_json);
    check("response_bytes", stored.response_bytes == response_bytes);
    check(
        "response_xxh64",
        stored.response_xxh64 == end.response_xxh64,
    );
    if let Some(bodies) = bodies {
        check("response_body", bodies.response_body == end.response_body);
    }
    fields
}

/// A replay that matches joins; one that differs is refused, naming the fields.
fn joined_or_refused(
    call_id: &str,
    step: &'static str,
    fields: Vec<String>,
) -> Result<ModelCallWrite, AuditError> {
    if fields.is_empty() {
        return Ok(ModelCallWrite::Joined);
    }
    Err(AuditError::ModelCallDivergence {
        call_id: call_id.to_owned(),
        step,
        fields: fields.into_boxed_slice(),
    })
}

/// Builds the exact row written by [`AuditDb::start_live_run`].
fn running_meta(start: &LiveRunStart) -> RunMeta {
    RunMeta {
        run_id: start.run_id.clone(),
        workflow_id: start.workflow_id.clone(),
        agent_id: start.agent_id.clone(),
        run_kind: start.run_kind.clone(),
        step_key: start.step_key.clone(),
        harness: start.harness.clone(),
        model: start.model.clone(),
        started_ms: start.started_ms,
        ended_ms: None,
        outcome: RUNNING_OUTCOME.to_owned(),
        usage_json: RUNNING_USAGE_JSON.to_owned(),
        transcript_xxh64: RUNNING_TRANSCRIPT_XXH64.to_owned(),
        // A live MCP session is not a spawned agent, so no deny declaration was
        // applied to it; `start_live_run`'s INSERT leaves the column NULL to
        // match, rather than claiming an empty set nobody chose.
        applied_deny_json: None,
        failure_detail: None,
        // A live MCP session is not an agent a workflow run spawned, and it
        // returns no terminal answer.
        workflow_run_id: None,
        output_bytes: None,
    }
}

/// Interprets only the complete canonical sentinel as Running. Partially
/// overwritten sentinels are corruption; all well-shaped terminal rows are
/// Finished, including legacy promoted rows whose end timestamp was unavailable.
fn classify_run(run: &RunMeta) -> Result<RunLifecycle, AuditError> {
    let running_fields = (
        run.ended_ms.is_none(),
        run.outcome == RUNNING_OUTCOME,
        run.usage_json == RUNNING_USAGE_JSON,
        run.transcript_xxh64 == RUNNING_TRANSCRIPT_XXH64,
    );
    if running_fields == (true, true, true, true) {
        return Ok(RunLifecycle::Running);
    }
    if run.outcome.trim().is_empty()
        || run.outcome == RUNNING_OUTCOME
        || run.transcript_xxh64.trim().is_empty()
    {
        return Err(AuditError::corrupt_run(
            &run.run_id,
            "has mixed running/terminal columns",
        ));
    }
    Ok(RunLifecycle::Finished)
}

/// Interprets only the exact empty-digest/negative-one-byte/success tuple as
/// Pending. The historical promoted-orphan tuple `("", 0, false)` is Finished;
/// every other empty-digest combination is malformed and fails closed.
fn classify_tool_call(call: &ToolCallRecord) -> Result<ToolCallLifecycle, AuditError> {
    if call.result_digest == PENDING_RESULT_DIGEST
        && call.result_bytes == PENDING_RESULT_BYTES
        && !call.is_error
    {
        return Ok(ToolCallLifecycle::Pending);
    }
    if call.result_digest == PENDING_RESULT_DIGEST && call.result_bytes == 0 && !call.is_error {
        return Ok(ToolCallLifecycle::Finished);
    }
    if call.result_digest.trim().is_empty() || call.result_bytes < 0 {
        return Err(AuditError::corrupt(format!(
            "tool call seq {} has mixed pending/terminal columns",
            call.seq
        )));
    }
    Ok(ToolCallLifecycle::Finished)
}

/// Requires a canonically finished run and rejects pending/malformed tool-call
/// bytes before SQL. Reuses the read-side lifecycle classifiers so promotion
/// cannot author any shape that a later query would reject as corrupt.
fn validate_completed_promotion(
    run: &RunMeta,
    tool_calls: &[ToolCallRecord],
) -> Result<(), AuditError> {
    match classify_run(run)? {
        RunLifecycle::Finished => {}
        RunLifecycle::Running => {
            return Err(AuditError::PromoteContainsPendingState {
                run_id: run.run_id.clone(),
                seq: None,
            });
        }
    }
    if run.output_bytes.is_some_and(|bytes| bytes < 0) {
        return Err(AuditError::InvalidRunCompletion {
            run_id: run.run_id.clone(),
            reason: "output_bytes must be non-negative".to_owned(),
        });
    }
    for call in tool_calls {
        if call.result_digest == PENDING_RESULT_DIGEST
            && call.result_bytes == PENDING_RESULT_BYTES
            && !call.is_error
        {
            return Err(AuditError::PromoteContainsPendingState {
                run_id: run.run_id.clone(),
                seq: Some(call.seq),
            });
        }
        if call.result_bytes < 0 {
            return Err(AuditError::InvalidToolCallCompletion {
                run_id: run.run_id.clone(),
                seq: call.seq,
                reason: "result_bytes must be non-negative".to_owned(),
            });
        }
        classify_tool_call(call)?;
    }
    Ok(())
}

/// Validates exact run terminal bytes before a state transition.
fn validate_run_finish(run: &RunMeta, finish: &LiveRunFinish) -> Result<(), AuditError> {
    let invalid = |reason: &str| AuditError::InvalidRunCompletion {
        run_id: run.run_id.clone(),
        reason: reason.to_owned(),
    };
    if finish.ended_ms < run.started_ms {
        return Err(invalid("ended_ms precedes started_ms"));
    }
    if finish.outcome.trim().is_empty() {
        return Err(invalid("outcome must be non-empty"));
    }
    if finish.outcome == RUNNING_OUTCOME {
        return Err(invalid("outcome 'running' is reserved"));
    }
    if finish.transcript_xxh64.trim().is_empty() {
        return Err(invalid("transcript_xxh64 must be non-empty"));
    }
    Ok(())
}

/// Validates exact call terminal metadata before acquiring the write lock.
fn validate_tool_call_finish(
    run_id: &str,
    seq: i64,
    finish: &LiveToolCallFinish,
) -> Result<(), AuditError> {
    let invalid = |reason: &str| AuditError::InvalidToolCallCompletion {
        run_id: run_id.to_owned(),
        seq,
        reason: reason.to_owned(),
    };
    if finish.result_digest.trim().is_empty() {
        return Err(invalid("result_digest must be non-empty"));
    }
    if finish.result_bytes < 0 {
        return Err(invalid("result_bytes must be non-negative"));
    }
    Ok(())
}

/// Reads one run. Inside a transaction the read holds its write lock.
fn read_run(conn: &Connection, run_id: &str) -> Result<Option<RunMeta>, AuditError> {
    conn.query_row(
        &format!("{RUN_SELECT} WHERE run_id = ?1"),
        [run_id],
        run_from_row,
    )
    .optional()
    .seal()
}

/// The run a live call belongs to, which must exist and be canonically running.
fn require_running(conn: &Connection, run_id: &str) -> Result<RunMeta, AuditError> {
    let Some(run) = read_run(conn, run_id)? else {
        return Err(AuditError::RunNotFound {
            run_id: run_id.to_owned(),
        });
    };
    if classify_run(&run)? != RunLifecycle::Running {
        return Err(AuditError::RunNotRunning {
            run_id: run_id.to_owned(),
        });
    }
    Ok(run)
}

/// Reads one call through an open transaction for precise CAS failure mapping.
fn read_tool_call(
    conn: &Connection,
    run_id: &str,
    seq: i64,
) -> Result<Option<ToolCallRecord>, AuditError> {
    conn.query_row(
        &format!("{CALL_SELECT} WHERE run_id = ?1 AND seq = ?2"),
        params![run_id, seq],
        tool_call_from_row,
    )
    .optional()
    .seal()
}

/// Counts canonical pending calls while validating every child row. A malformed
/// mixed sentinel blocks run finalization as corruption, not as a false terminal.
fn pending_call_count_in_tx(conn: &Connection, run_id: &str) -> Result<u64, AuditError> {
    let calls = query_all(
        conn,
        &format!("{CALL_SELECT} WHERE run_id = ?1 ORDER BY seq"),
        [run_id],
        tool_call_from_row,
    )?;
    let mut pending = 0_u64;
    for record in &calls {
        if classify_tool_call(record)? == ToolCallLifecycle::Pending {
            pending = pending
                .checked_add(1)
                .ok_or_else(|| AuditError::corrupt("pending-call count overflow"))?;
        }
    }
    Ok(pending)
}

/// Every row `sql` answers, decoded, in the statement's order. The statement
/// is stepped to its end, so no row hides behind a cap.
fn query_all<T, P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
    row_to: fn(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, AuditError> {
    let mut statement = conn.prepare(sql).seal()?;
    let rows = statement.query_map(params, row_to).seal()?;
    rows.collect::<rusqlite::Result<_>>().seal()
}

/// Runs a write whose statement ends in `RETURNING` and counts the rows it
/// wrote.
///
/// A caller that branches on how many rows a write touched counts the rows the
/// statement itself returned. SQLite's change counter belongs to the
/// connection, not the statement: it still holds an earlier write's count
/// after a statement that is not an INSERT, UPDATE or DELETE.
fn returned_rows<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> Result<u64, AuditError> {
    let mut statement = conn.prepare(sql).seal()?;
    debug_assert!(
        statement.column_count() > 0,
        "a counted write must end in RETURNING, or it counts nothing: {sql}"
    );
    let mut rows = statement.query(params).seal()?;
    let mut count = 0_u64;
    while rows.next().seal()?.is_some() {
        count += 1;
    }
    Ok(count)
}

/// Validates every contribution's `pct` lies in the closed FRACTION range
/// `[0.0, 1.0]` BEFORE any write (validate-all-before-any-write, like the
/// `run_id` check). audit.db stores a fraction, never a percent: a percent-scaled
/// value (fusion `0..100`) slipping in verbatim would be a silent 100x unit
/// error, so it is rejected fail-loud ([`AuditError::PctOutOfRange`]) rather than
/// clamped or stored. `RangeInclusive::contains` returns `false` for NaN /
/// infinite, so those are rejected too.
fn validate_contributions(contributions: &[Contribution]) -> Result<(), AuditError> {
    for c in contributions {
        if !(0.0..=1.0).contains(&c.pct) {
            return Err(AuditError::PctOutOfRange {
                agent_id: c.agent_id.clone(),
                pct: c.pct,
            });
        }
    }
    Ok(())
}

/// Verbatim-inserts one run + its tool-call stream + contributions into the open
/// transaction `tx` (one INSERT per record). Shared by [`AuditDb::promote`] (dup
/// `run_id` fails loud on the `runs` PK) and [`AuditDb::promote_if_absent`]
/// (which guards absence first). Does NOT commit — the caller owns the txn
/// boundary so it can wrap the insert with a prior existence probe atomically.
fn insert_run_atomic(
    tx: &Connection,
    run: &RunMeta,
    tool_calls: &[ToolCallRecord],
    contributions: &[Contribution],
) -> Result<(), AuditError> {
    tx.execute(
        "INSERT INTO runs (
            run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
            started_at, ended_at, outcome, usage_json, transcript_xxh64,
            applied_deny_json, failure_detail, workflow_run_id, output_bytes
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            run.run_id,
            run.workflow_id,
            run.agent_id,
            run.run_kind,
            run.step_key,
            run.harness,
            run.model,
            stored_at(run.started_ms)?,
            stored_at_opt(run.ended_ms)?,
            run.outcome,
            run.usage_json,
            run.transcript_xxh64,
            // Verbatim, and NULL only for a run that declared nothing: an empty
            // declaration must stay readable as a choice.
            run.applied_deny_json,
            run.failure_detail,
            run.workflow_run_id,
            run.output_bytes,
        ],
    )
    .seal()?;

    for call in tool_calls {
        tx.execute(
            "INSERT INTO tool_calls (
                run_id, seq, at, tool_name, args_json, result_digest, result_bytes, is_error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                run.run_id,
                call.seq,
                stored_at(call.ts_ms)?,
                call.tool_name,
                call.args_json,
                call.result_digest,
                call.result_bytes,
                call.is_error,
            ],
        )
        .seal()?;
    }

    for c in contributions {
        tx.execute(
            "INSERT INTO contributions (
                run_id, step_key, region_anchor_xxh64, agent_id, pct
             ) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                run.run_id,
                c.step_key,
                c.region_anchor_xxh64,
                c.agent_id,
                c.pct,
            ],
        )
        .seal()?;
    }
    Ok(())
}

/// `ms` epoch milliseconds in the one stored time form. Callers hand this
/// crate epoch millis; only the stored form reaches the file.
fn stored_at(ms: i64) -> Result<String, AuditError> {
    Ok(hylla_sqlite::utc::format_ms(ms)?)
}

/// A retention window in whole milliseconds, saturated at `i64::MAX` so an
/// implausibly long window stays bounded instead of failing.
fn window_ms(window: Duration) -> i64 {
    i64::try_from(window.as_millis()).unwrap_or(i64::MAX)
}

/// The stored time `window_ms` before `now_ms`. No stored time is older than
/// the earliest storable one, so a cutoff before it is held there and matches
/// nothing, exactly as the true cutoff would.
fn cutoff_at(now_ms: i64, window_ms: i64) -> Result<String, AuditError> {
    stored_at(
        now_ms
            .saturating_sub(window_ms)
            .max(hylla_sqlite::utc::MIN_MS),
    )
}

/// As [`stored_at`], for a time that may be absent.
fn stored_at_opt(ms: Option<i64>) -> Result<Option<String>, AuditError> {
    ms.map(stored_at).transpose()
}

/// Column `idx` of `row`, a stored time, as epoch milliseconds. Text in any
/// other shape is a conversion failure naming the column, never a guess.
fn ms_at(row: &Row<'_>, idx: usize) -> rusqlite::Result<i64> {
    let text: String = row.get(idx)?;
    hylla_sqlite::utc::parse_ms(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

/// As [`ms_at`], for a column that may be NULL.
fn ms_at_opt(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<i64>> {
    let text: Option<String> = row.get(idx)?;
    text.map(|text| {
        hylla_sqlite::utc::parse_ms(&text).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
        })
    })
    .transpose()
}

/// The most runs, workflow audit reports or model calls one retention
/// transaction removes or compacts. Small enough that one transaction stays
/// short, so a writer waits behind one batch of a large backlog, never all of
/// it; large enough that a daily pass over an ordinary day takes one.
pub const GC_BATCH: usize = 500;

/// One batch of [`AuditDb::gc`]: at most `limit` runs past `cutoff`, each with
/// its tool calls and contributions, and at most `limit` reports written before
/// it. The runs are chosen before any is deleted, so a run's age is read from
/// calls that are all still there.
fn gc_batch(
    tx: &Transaction<'_>,
    cutoff: &str,
    limit: i64,
    scheduled: Option<&[String]>,
) -> Result<GcReport, AuditError> {
    let manual;
    let expired = if let Some(ids) = scheduled {
        ids
    } else {
        manual = query_all(
            tx,
            "SELECT run_id FROM runs WHERE COALESCE(ended_at, \
         (SELECT MAX(at) FROM tool_calls WHERE tool_calls.run_id = runs.run_id), started_at) < ?1 \
         ORDER BY run_id LIMIT ?2",
            params![cutoff, limit],
            |row| row.get::<_, String>(0),
        )?;
        &manual
    };
    let mut pruned_calls = 0;
    let mut pruned_runs = 0;
    let mut still_expired = tx
        .prepare("SELECT EXISTS(SELECT 1 FROM runs WHERE run_id = ?1 AND ended_at < ?2)")
        .seal()?;
    let mut delete_calls = tx
        .prepare("DELETE FROM tool_calls WHERE run_id = ?1")
        .seal()?;
    let mut eligible = Vec::with_capacity(expired.len());
    let mut delete_run = tx.prepare("DELETE FROM runs WHERE run_id = ?1").seal()?;
    for run_id in expired {
        // A competing pass may have removed the original row and a live run
        // may now hold its id. Check before deleting any child rows.
        if scheduled.is_some()
            && !still_expired
                .query_row(params![run_id, cutoff], |row| row.get::<_, bool>(0))
                .seal()?
        {
            continue;
        }
        eligible.push(run_id);
    }
    if !eligible.is_empty() {
        // Contributions have no run_id index. Scan them once for this batch.
        let slots = vec!["?"; eligible.len()].join(",");
        tx.execute(
            &format!("DELETE FROM contributions WHERE run_id IN ({slots})"),
            rusqlite::params_from_iter(eligible.iter().copied()),
        )
        .seal()?;
    }
    for run_id in eligible {
        pruned_calls += delete_calls.execute([run_id]).seal()? as u64;
        pruned_runs += delete_run.execute([run_id]).seal()? as u64;
    }
    // A report ages from when it was written: the runs it was computed from are
    // older still, so they are already past the window with it.
    let pruned_workflow_audits = tx
        .execute(
            "DELETE FROM workflow_audits WHERE workflow_run_id IN \
             (SELECT workflow_run_id FROM workflow_audits WHERE created_at < ?1 LIMIT ?2)",
            params![cutoff, limit],
        )
        .seal()? as u64;
    Ok(GcReport {
        pruned_runs,
        pruned_calls,
        pruned_workflow_audits,
    })
}

/// One compaction batch of [`AuditDb::gc_model_calls`]: at most `limit` calls
/// started before `cutoff` lose their bodies and are marked compacted at
/// `now_at`. Only a call that still holds a body row is compacted, so a call
/// missing its bodies by fault stays visible as a fault; a compacted call that
/// still holds a body is one too, and fails the batch.
fn compact_model_calls(
    tx: &Transaction<'_>,
    cutoff: &str,
    now_at: &str,
    limit: i64,
) -> Result<u64, AuditError> {
    let compacted = tx
        .execute(
            "UPDATE model_calls SET compacted_at = ?2 WHERE call_id IN \
             (SELECT call_id FROM model_calls \
              WHERE started_at < ?1 AND compacted_at IS NULL \
              AND call_id IN (SELECT call_id FROM model_call_bodies) \
              ORDER BY started_at, call_id LIMIT ?3)",
            params![cutoff, now_at, limit],
        )
        .seal()? as u64;
    let removed_bodies = tx
        .execute(
            "DELETE FROM model_call_bodies WHERE call_id IN \
             (SELECT call_id FROM model_calls \
              WHERE started_at < ?1 AND compacted_at IS NOT NULL)",
            [cutoff],
        )
        .seal()? as u64;
    if removed_bodies != compacted {
        return Err(AuditError::corrupt(format!(
            "model call retention marked {compacted} calls compacted \
             but removed {removed_bodies} body rows"
        )));
    }
    Ok(compacted)
}

/// Runs a scalar `COUNT(*)` with a single TEXT `?1` parameter (e.g. a `run_id`
/// existence / row-count probe).
fn count_text(conn: &Connection, sql: &str, param: &str) -> Result<u64, AuditError> {
    let n: i64 = conn.query_row(sql, [param], |row| row.get(0)).seal()?;
    Ok(n.max(0) as u64)
}

/// Reads one scalar TEXT column with a single TEXT `?1` parameter (e.g. the
/// stored `transcript_xxh64` for a divergence check). Errs [`AuditError::CorruptRow`]
/// if the query returns no row (the caller has already confirmed the row exists).
fn scalar_text(conn: &Connection, sql: &str, param: &str) -> Result<String, AuditError> {
    conn.query_row(sql, [param], |row| row.get(0))
        .optional()
        .seal()?
        .ok_or_else(|| AuditError::corrupt("scalar TEXT query returned no row"))
}

/// Cursor-drained list read with no silent cap. `base_sql` MUST end after
/// its `ORDER BY`; this appends the `LIMIT` clause and fetches `limit + 1` as a
/// truncation probe (dropped from `items`). A limit-less read drains fully.
fn list_drained<T>(
    conn: &Connection,
    base_sql: &str,
    params: Vec<Value>,
    limit: Option<usize>,
    row_to: fn(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Listing<T>, AuditError> {
    match limit {
        Some(n) => {
            let probe = n.saturating_add(1);
            let idx = params.len() + 1;
            let mut all = params;
            all.push(Value::Integer(probe as i64));
            let sql = format!("{base_sql} LIMIT ?{idx}");
            let mut statement = conn.prepare(&sql).seal()?;
            let mut rows = statement.query(rusqlite::params_from_iter(all)).seal()?;
            // The page is sized by the rows read, never by `limit`: a
            // caller-supplied `usize::MAX` must not become an allocation.
            let mut items = Vec::new();
            let mut count = 0usize;
            while let Some(row) = rows.next().seal()? {
                count += 1;
                if count <= n {
                    items.push(row_to(row).seal()?);
                }
            }
            Ok(Listing {
                items,
                truncated: count > n,
            })
        }
        None => Ok(Listing {
            items: query_all(conn, base_sql, rusqlite::params_from_iter(params), row_to)?,
            truncated: false,
        }),
    }
}

/// Reconstructs a [`RunMeta`] from a `RUN_SELECT` row.
fn run_from_row(row: &Row<'_>) -> rusqlite::Result<RunMeta> {
    Ok(RunMeta {
        run_id: row.get(0)?,
        workflow_id: row.get(1)?,
        agent_id: row.get(2)?,
        run_kind: row.get(3)?,
        step_key: row.get(4)?,
        harness: row.get(5)?,
        model: row.get(6)?,
        started_ms: ms_at(row, 7)?,
        ended_ms: ms_at_opt(row, 8)?,
        outcome: row.get(9)?,
        usage_json: row.get(10)?,
        transcript_xxh64: row.get(11)?,
        applied_deny_json: row.get(12)?,
        failure_detail: row.get(13)?,
        workflow_run_id: row.get(14)?,
        output_bytes: row.get(15)?,
    })
}

/// Reconstructs a [`ToolCallRecord`] from a `CALL_SELECT` row.
fn tool_call_from_row(row: &Row<'_>) -> rusqlite::Result<ToolCallRecord> {
    Ok(ToolCallRecord {
        seq: row.get(0)?,
        ts_ms: ms_at(row, 1)?,
        tool_name: row.get(2)?,
        args_json: row.get(3)?,
        result_digest: row.get(4)?,
        result_bytes: row.get(5)?,
        is_error: row.get::<_, i64>(6)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;

    /// A file-backed audit.db, plus a rival connection on it holding an
    /// EXCLUSIVE lock, standing in for another process mid-write.
    async fn audit_and_rival_holding_the_lock(
        policy: LockPolicy,
    ) -> (tempfile::TempDir, camino::Utf8PathBuf, AuditDb, Connection) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        let db = AuditDb::open(&path, policy).await.expect("create");
        let rival = Connection::open(path.as_std_path()).expect("second handle");
        rival
            .execute_batch("BEGIN EXCLUSIVE")
            .expect("take the lock");
        (dir, path, db, rival)
    }

    /// An opened audit.db writes ahead to its log and syncs it only at a
    /// checkpoint: a call's rows wait on no disk sync, and a row committed
    /// survives the app or serve ending, however it ends.
    #[tokio::test]
    async fn an_opened_audit_db_writes_ahead_and_syncs_at_checkpoints() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        let policy = LockPolicy::from_millis(1000, 2, 0, 0).expect("policy");
        let db = AuditDb::open(&path, policy).await.expect("open");
        let (mode, sync): (String, i64) = db
            .conn
            .with_conn(|conn| {
                Ok::<_, hylla_sqlite::Fault>((
                    conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))?,
                    conn.query_row("PRAGMA synchronous", (), |row| row.get(0))?,
                ))
            })
            .await
            .expect("pragmas");
        assert_eq!(mode, "wal");
        assert_eq!(sync, 1, "synchronous = NORMAL");
        // The mode lives in the file: another process opening it shares it.
        let other = Connection::open(path.as_std_path()).expect("second handle");
        let seen: String = other
            .query_row("PRAGMA journal_mode", (), |row| row.get(0))
            .expect("mode");
        assert_eq!(seen, "wal");
    }

    /// The declared in-statement wait is the wait the opened connection uses.
    #[tokio::test]
    async fn the_declared_busy_wait_is_set_on_the_opened_connection() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        let policy = LockPolicy::from_millis(4321, 2, 0, 0).expect("policy");
        let db = AuditDb::open(&path, policy).await.expect("open");
        let wait: i64 = db
            .conn()
            .await
            .query_row("PRAGMA busy_timeout", (), |row| row.get(0))
            .expect("read the wait");
        assert_eq!(wait, 4321);
    }

    /// The declared bound, spent: a write behind a lock held throughout fails
    /// loud, typed, naming the file and the attempts, and stores nothing.
    #[tokio::test]
    async fn a_write_behind_a_lock_held_past_the_declared_policy_fails_loud_naming_the_file() {
        let policy = LockPolicy::from_millis(0, 3, 1, 4).expect("policy");
        let (_dir, path, db, rival) = audit_and_rival_holding_the_lock(policy).await;
        let err = db
            .promote(&run("held", None, "agent", 1), &[], &[])
            .await
            .expect_err("a held lock refuses the write");
        let AuditError::LockContended {
            ref database,
            attempts,
            primary_code,
        } = err
        else {
            panic!("expected the declared contention failure, got {err:?}");
        };
        assert_eq!(database, path.as_str());
        assert_eq!(attempts, 3);
        assert_eq!(primary_code, 5);
        assert!(err.to_string().contains(path.as_str()), "{err}");
        rival.execute_batch("COMMIT").expect("release");
        assert!(
            db.run("held").await.expect("read").is_none(),
            "nothing stored"
        );
    }

    /// The attempts alone, with SQLite's own wait at zero, outlast a lock the
    /// rival lets go partway through: the write waits, then lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_waits_out_a_rivals_lock_across_attempts_then_lands() {
        let policy = LockPolicy::from_millis(0, 200, 5, 10).expect("policy");
        let (_dir, _path, db, rival) = audit_and_rival_holding_the_lock(policy).await;
        let released = Arc::new(AtomicBool::new(false));
        let release = {
            let released = Arc::clone(&released);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                released.store(true, Ordering::SeqCst);
                rival.execute_batch("COMMIT").expect("release the lock");
            })
        };
        db.promote(&run("waited", None, "agent", 1), &[], &[])
            .await
            .expect("the write waits out the lock");
        assert!(
            released.load(Ordering::SeqCst),
            "the write landed only after the release"
        );
        release.join().expect("the holder released");
        assert!(db.run("waited").await.expect("read").is_some());
    }

    /// An open that meets another process's write lock WAITS for it, rather than failing
    /// `database is locked` — measured when concurrent agents each started a `hylla serve`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn open_waits_out_a_held_write_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("create");

        let holder = Connection::open(path.as_std_path()).expect("second handle");
        holder
            .execute_batch("BEGIN EXCLUSIVE")
            .expect("take the lock");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            holder.execute_batch("COMMIT").expect("release the lock");
        });

        AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("an open behind a held lock waits for it");
        release.join().expect("the holder released");
    }

    /// A file already at this build's version is opened by reads alone, so a rival's write
    /// lock, held for the whole open, does not refuse it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_current_file_opens_while_a_rival_holds_the_write_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("create");

        let holder = Connection::open(path.as_std_path()).expect("second handle");
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .expect("take the write lock");
        let short = hylla_sqlite::LockPolicy::from_millis(10, 2, 1, 1).expect("a valid policy");

        AuditDb::open(&path, short)
            .await
            .expect("a current file needs no write lock to open");
        holder.execute_batch("ROLLBACK").expect("release the lock");
    }

    /// Every row `sql` answers on the store's own connection, decoded.
    async fn rows<T>(
        db: &AuditDb,
        sql: &str,
        row_to: fn(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let conn = db.conn().await;
        query_all(&conn, sql, (), row_to).expect("query")
    }

    fn run(id: &str, workflow: Option<&str>, agent: &str, started_ms: i64) -> RunMeta {
        RunMeta {
            run_id: id.to_owned(),
            workflow_id: workflow.map(str::to_owned),
            agent_id: agent.to_owned(),
            run_kind: "enrichment".to_owned(),
            step_key: Some("s1".to_owned()),
            harness: "claude".to_owned(),
            model: "opus".to_owned(),
            started_ms,
            ended_ms: Some(started_ms + 1_000),
            outcome: "ok".to_owned(),
            usage_json: r#"{"in":10,"out":20}"#.to_owned(),
            transcript_xxh64: "deadbeef".to_owned(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: None,
            output_bytes: None,
        }
    }

    fn call(seq: i64) -> ToolCallRecord {
        ToolCallRecord {
            seq,
            ts_ms: 1_000 + seq,
            tool_name: "hylla_skill_x".to_owned(),
            args_json: "{}".to_owned(),
            result_digest: "abc".to_owned(),
            result_bytes: 42,
            is_error: seq % 2 == 1,
        }
    }

    fn contrib(agent: &str, pct: f64) -> Contribution {
        Contribution {
            step_key: Some("s1".to_owned()),
            region_anchor_xxh64: "cafe".to_owned(),
            agent_id: agent.to_owned(),
            pct,
        }
    }

    fn live_run(id: &str) -> LiveRunStart {
        LiveRunStart {
            run_id: id.to_owned(),
            workflow_id: Some("wf-live".to_owned()),
            agent_id: "native-codex".to_owned(),
            run_kind: "native_mcp".to_owned(),
            step_key: None,
            harness: "codex".to_owned(),
            model: "gpt-live".to_owned(),
            started_ms: 10_000,
        }
    }

    fn live_run_finish() -> LiveRunFinish {
        LiveRunFinish {
            ended_ms: 20_000,
            outcome: "ok".to_owned(),
            usage_json: r#"{"input":7,"output":11}"#.to_owned(),
            transcript_xxh64: "feedface".to_owned(),
        }
    }

    fn live_call(name: &str) -> LiveToolCallStart {
        LiveToolCallStart {
            ts_ms: 12_000,
            tool_name: name.to_owned(),
            args_json: format!(r#"{{"tool":"{name}"}}"#),
        }
    }

    fn live_call_finish(digest: &str) -> LiveToolCallFinish {
        LiveToolCallFinish {
            result_digest: digest.to_owned(),
            result_bytes: 17,
            is_error: false,
        }
    }

    /// A killed agent's open runs close with the caller's ending, an unanswered call becomes an
    /// orphan, and another agent's open run and the agent's own finished run are untouched.
    #[tokio::test]
    async fn abandoned_live_runs_close_only_for_their_agent() {
        let db = AuditDb::open_in_memory().await.expect("audit");
        db.start_live_run(&live_run("killed-mid-call"))
            .await
            .expect("start");
        let pending = db
            .start_live_tool_call("killed-mid-call", &live_call("t"))
            .await
            .expect("pending call");
        db.start_live_run(&live_run("already-done"))
            .await
            .expect("start");
        db.finish_live_run("already-done", &live_run_finish())
            .await
            .expect("finish");
        let mut other = live_run("someone-else");
        other.agent_id = "another-agent".to_owned();
        db.start_live_run(&other).await.expect("start");

        let mut killed = live_run_finish();
        killed.outcome = "killed".to_owned();
        let closed = db
            .close_abandoned_live_runs("native-codex", &killed)
            .await
            .expect("close");
        assert_eq!(closed, ["killed-mid-call"]);

        let run = db
            .run_lifecycle("killed-mid-call")
            .await
            .expect("read")
            .expect("row");
        assert_eq!(run.lifecycle, RunLifecycle::Finished);
        assert_eq!(run.meta.outcome, "killed");
        let calls = db
            .tool_call_lifecycles("killed-mid-call", None)
            .await
            .expect("calls");
        assert_eq!(calls.items[0].record.seq, pending.record.seq);
        assert_eq!(calls.items[0].lifecycle, ToolCallLifecycle::Finished);
        assert_eq!(
            db.run("already-done")
                .await
                .expect("read")
                .expect("row")
                .outcome,
            "ok"
        );
        assert_eq!(
            db.run_lifecycle("someone-else")
                .await
                .expect("read")
                .expect("row")
                .lifecycle,
            RunLifecycle::Running
        );
        assert!(
            db.close_abandoned_live_runs("native-codex", &killed)
                .await
                .expect("second close")
                .is_empty()
        );
    }

    /// A live run and pre-dispatch request intent survive handle/process-shaped
    /// reopen, remain typed Running/Pending after the writer drops, then finish
    /// with exact result/run bytes and remain Finished on another reopen.
    #[tokio::test]
    async fn on_disk_live_lifecycle_is_crash_visible_and_exact_after_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        {
            let db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
                .await
                .expect("first handle");
            db.start_live_run(&live_run("live"))
                .await
                .expect("durable run intent");
            let pending = db
                .start_live_tool_call("live", &live_call("hylla_gdd_read"))
                .await
                .expect("durable call intent");
            assert_eq!(pending.record.seq, 0);
            assert_eq!(pending.lifecycle, ToolCallLifecycle::Pending);
            assert_eq!(pending.record.result_bytes, PENDING_RESULT_BYTES);
        }

        let second = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("second handle");
        let running = second
            .run_lifecycle("live")
            .await
            .expect("query run")
            .expect("run exists");
        assert_eq!(running.lifecycle, RunLifecycle::Running);
        assert_eq!(running.meta.ended_ms, None);
        let calls = second
            .tool_call_lifecycles("live", None)
            .await
            .expect("query pending");
        assert_eq!(calls.items.len(), 1);
        assert_eq!(calls.items[0].lifecycle, ToolCallLifecycle::Pending);
        assert_eq!(
            calls.items[0].record.args_json,
            r#"{"tool":"hylla_gdd_read"}"#
        );

        let finished_call = second
            .finish_live_tool_call("live", 0, &live_call_finish("result-xxh64"))
            .await
            .expect("finish call");
        assert_eq!(finished_call.lifecycle, ToolCallLifecycle::Finished);
        assert_eq!(finished_call.record.result_digest, "result-xxh64");
        assert_eq!(finished_call.record.result_bytes, 17);
        second
            .finish_live_run("live", &live_run_finish())
            .await
            .expect("finish run");
        drop(second);

        let third = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("third handle");
        let finished = third
            .run_lifecycle("live")
            .await
            .expect("query run")
            .expect("run exists");
        assert_eq!(finished.lifecycle, RunLifecycle::Finished);
        assert_eq!(finished.meta.ended_ms, Some(20_000));
        assert_eq!(finished.meta.outcome, "ok");
        assert_eq!(finished.meta.usage_json, r#"{"input":7,"output":11}"#);
        assert_eq!(finished.meta.transcript_xxh64, "feedface");
        let calls = third
            .tool_call_lifecycles("live", None)
            .await
            .expect("query finished call");
        assert_eq!(calls.items[0].lifecycle, ToolCallLifecycle::Finished);
        assert_eq!(calls.items[0].record.result_digest, "result-xxh64");
    }

    /// Two independently opened file handles repeatedly race pending-call
    /// allocation. `BEGIN IMMEDIATE` precedes `MAX(seq)+1`, so every call commits
    /// once with a unique, gapless sequence.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_on_disk_handles_allocate_unique_gapless_live_sequences() {
        use std::sync::Arc;
        use tokio::sync::Barrier;

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let left = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("left handle");
        let right = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("right handle");
        left.start_live_run(&live_run("race-seq"))
            .await
            .expect("start run");

        let mut tasks = Vec::new();
        let barrier = Arc::new(Barrier::new(17));
        for n in 0..16 {
            let db = if n % 2 == 0 {
                left.clone()
            } else {
                right.clone()
            };
            let barrier = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                db.start_live_tool_call("race-seq", &live_call(&format!("tool-{n}")))
                    .await
            }));
        }
        barrier.wait().await;
        let mut allocated = Vec::new();
        for task in tasks {
            allocated.push(
                task.await
                    .expect("join")
                    .expect("serialized allocation")
                    .record
                    .seq,
            );
        }
        allocated.sort_unstable();
        assert_eq!(allocated, (0_i64..16).collect::<Vec<_>>());

        let durable = right
            .tool_call_lifecycles("race-seq", None)
            .await
            .expect("query");
        assert_eq!(durable.items.len(), 16);
        assert_eq!(
            durable
                .items
                .iter()
                .map(|call| call.record.seq)
                .collect::<Vec<_>>(),
            (0_i64..16).collect::<Vec<_>>()
        );
        assert!(
            durable
                .items
                .iter()
                .all(|call| call.lifecycle == ToolCallLifecycle::Pending)
        );
    }

    /// Two independent handles finishing one pending row are a single-winner
    /// compare-and-set: one exact result lands and the loser fails typed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_on_disk_handles_finish_one_call_exactly_once() {
        use std::sync::Arc;
        use tokio::sync::Barrier;

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let left = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("left handle");
        let right = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("right handle");
        left.start_live_run(&live_run("race-finish"))
            .await
            .expect("start run");
        left.start_live_tool_call("race-finish", &live_call("hylla_gdd_edit"))
            .await
            .expect("start call");

        let barrier = Arc::new(Barrier::new(3));
        let lbarrier = Arc::clone(&barrier);
        let ltask = tokio::spawn(async move {
            lbarrier.wait().await;
            left.finish_live_tool_call("race-finish", 0, &live_call_finish("left"))
                .await
        });
        let rbarrier = Arc::clone(&barrier);
        let rtask = tokio::spawn(async move {
            rbarrier.wait().await;
            right
                .finish_live_tool_call("race-finish", 0, &live_call_finish("right"))
                .await
        });
        barrier.wait().await;
        let lresult = ltask.await.expect("left join");
        let rresult = rtask.await.expect("right join");
        assert_eq!(
            usize::from(lresult.is_ok()) + usize::from(rresult.is_ok()),
            1
        );
        let loser = if let Err(error) = lresult {
            error
        } else {
            rresult.expect_err("right loses when left wins")
        };
        assert!(matches!(loser, AuditError::ToolCallNotPending { .. }));

        let verify = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("verify handle");
        let calls = verify
            .tool_call_lifecycles("race-finish", None)
            .await
            .expect("query");
        assert_eq!(calls.items.len(), 1);
        assert_eq!(calls.items[0].lifecycle, ToolCallLifecycle::Finished);
        assert!(["left", "right"].contains(&calls.items[0].record.result_digest.as_str()));
    }

    /// Run finish cannot cross a concurrent pre-dispatch insert: the file lock
    /// yields exactly one legal serialization and never a Finished run with a
    /// pending child.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_on_disk_handles_serialize_run_finish_against_call_start() {
        use std::sync::Arc;
        use tokio::sync::Barrier;

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let finisher = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("finish handle");
        let starter = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("start handle");
        finisher
            .start_live_run(&live_run("race-run"))
            .await
            .expect("start run");

        let barrier = Arc::new(Barrier::new(3));
        let finish_barrier = Arc::clone(&barrier);
        let finish_task = tokio::spawn(async move {
            finish_barrier.wait().await;
            finisher
                .finish_live_run("race-run", &live_run_finish())
                .await
        });
        let start_barrier = Arc::clone(&barrier);
        let start_task = tokio::spawn(async move {
            start_barrier.wait().await;
            starter
                .start_live_tool_call("race-run", &live_call("hylla_gdd_commit"))
                .await
        });
        barrier.wait().await;
        let finish_result = finish_task.await.expect("finish join");
        let start_result = start_task.await.expect("start join");

        match (finish_result, start_result) {
            (Ok(_), Err(AuditError::RunNotRunning { .. })) => {}
            (Err(AuditError::PendingToolCalls { count: 1, .. }), Ok(_)) => {}
            (finish, start) => panic!("illegal serialization: finish={finish:?} start={start:?}"),
        }

        let verify = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("verify handle");
        let run = verify
            .run_lifecycle("race-run")
            .await
            .expect("query run")
            .expect("run");
        let calls = verify
            .tool_call_lifecycles("race-run", None)
            .await
            .expect("query calls");
        assert!(
            (run.lifecycle == RunLifecycle::Finished && calls.items.is_empty())
                || (run.lifecycle == RunLifecycle::Running
                    && calls.items.len() == 1
                    && calls.items[0].lifecycle == ToolCallLifecycle::Pending)
        );
    }

    /// Completed-transcript promotion cannot absorb or author reserved live
    /// sentinels; both failures occur before modifying durable rows.
    #[tokio::test]
    async fn promotion_rejects_running_and_pending_sentinels() {
        let db = AuditDb::open_in_memory().await.expect("open");
        db.start_live_run(&live_run("live"))
            .await
            .expect("start live");
        let err = db
            .promote_if_absent(&run("live", None, "a", 1), &[call(0)], &[])
            .await
            .expect_err("live row must not be absorbed");
        assert!(matches!(
            err,
            AuditError::PromoteContainsPendingState { seq: None, .. }
        ));
        assert_eq!(
            db.run_lifecycle("live")
                .await
                .expect("query")
                .expect("run")
                .lifecycle,
            RunLifecycle::Running
        );

        let mut pending = call(0);
        pending.result_digest.clear();
        pending.result_bytes = PENDING_RESULT_BYTES;
        pending.is_error = false;
        let err = db
            .promote(&run("promote", None, "a", 1), &[pending], &[])
            .await
            .expect_err("pending call cannot be promoted");
        assert!(matches!(
            err,
            AuditError::PromoteContainsPendingState { seq: Some(0), .. }
        ));
        assert!(db.run("promote").await.expect("query").is_none());

        // A harness transcript may end after tool intent but before a result
        // event. Its historical terminal encoding is NOT the live pending
        // sentinel and must remain promotable/queryable as Finished.
        let mut orphan = call(0);
        orphan.result_digest.clear();
        orphan.result_bytes = 0;
        orphan.is_error = false;
        db.promote(&run("orphan", None, "a", 1), &[orphan.clone()], &[])
            .await
            .expect("orphan partial transcript remains promotable");
        let stored = db
            .tool_call_lifecycles("orphan", None)
            .await
            .expect("query orphan");
        assert_eq!(stored.items.len(), 1);
        assert_eq!(stored.items[0].lifecycle, ToolCallLifecycle::Finished);
        assert_eq!(stored.items[0].record, orphan);

        let mut malformed = call(0);
        malformed.result_digest.clear();
        malformed.result_bytes = 0;
        malformed.is_error = true;
        let err = db
            .promote(&run("malformed", None, "a", 1), &[malformed], &[])
            .await
            .expect_err("non-orphan empty-digest tuple fails closed");
        // A call's row names no run of its own, so its words carry none.
        assert!(
            matches!(&err, AuditError::CorruptRow { run_id: None, .. }),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            "stored audit row failed to reconstruct a valid value: \
             tool call seq 0 has mixed pending/terminal columns"
        );
        assert!(db.run("malformed").await.expect("query").is_none());

        // A result of zero bytes is a real result: with its digest it is Finished, never
        // taken for a malformed row.
        let mut empty_result = call(0);
        empty_result.result_bytes = 0;
        db.promote(&run("empty-result", None, "a", 1), &[empty_result], &[])
            .await
            .expect("a zero-byte result is promotable");
        let stored = db
            .tool_call_lifecycles("empty-result", None)
            .await
            .expect("query empty result");
        assert_eq!(stored.items.len(), 1);
        assert_eq!(stored.items[0].lifecycle, ToolCallLifecycle::Finished);
    }

    /// Both promotion entrypoints reuse the read-side lifecycle classifier
    /// before SQL: malformed terminal rows never land, while legacy finished
    /// rows whose end timestamp was unavailable remain accepted.
    #[tokio::test]
    async fn promotion_rejects_malformed_runs_without_writes_and_keeps_legacy_finished_rows() {
        let db = AuditDb::open_in_memory().await.expect("open");

        for (id, mutate) in [
            ("empty-outcome", |run: &mut RunMeta| {
                run.outcome.clear();
            }),
            ("blank-transcript", |run: &mut RunMeta| {
                run.transcript_xxh64 = " \t\n".to_owned();
            }),
        ] as [(&str, fn(&mut RunMeta)); 2]
        {
            let mut malformed = run(id, None, "a", 1);
            mutate(&mut malformed);

            let strict = db
                .promote(&malformed, &[call(0)], &[])
                .await
                .expect_err("strict promotion rejects malformed run");
            // The run is a field, so a caller that names it already can leave it out; the
            // error's own words still name it, once.
            assert!(
                matches!(&strict, AuditError::CorruptRow { run_id: Some(r), .. } if r == id),
                "{strict:?}"
            );
            assert_eq!(
                strict.to_string(),
                format!(
                    "stored audit row failed to reconstruct a valid value: \
                     run {id} has mixed running/terminal columns"
                )
            );
            assert!(db.run(id).await.expect("query strict").is_none());

            let idempotent = db
                .promote_if_absent(&malformed, &[call(0)], &[])
                .await
                .expect_err("idempotent promotion rejects malformed run");
            assert!(
                matches!(&idempotent, AuditError::CorruptRow { run_id: Some(r), .. } if r == id),
                "{idempotent:?}"
            );
            assert!(db.run(id).await.expect("query idempotent").is_none());
        }

        let mut legacy = run("legacy-no-ended-ms", None, "a", 1);
        legacy.ended_ms = None;
        db.promote(&legacy, &[call(0)], &[])
            .await
            .expect("legacy finished row without ended_ms remains promotable");
        db.promote_if_absent(&legacy, &[call(0)], &[])
            .await
            .expect("legacy finished row remains idempotently promotable");
        let stored = db
            .run_lifecycle("legacy-no-ended-ms")
            .await
            .expect("query legacy")
            .expect("legacy row exists");
        assert_eq!(stored.lifecycle, RunLifecycle::Finished);
        assert_eq!(stored.meta, legacy);
    }

    /// Every illegal lifecycle edge is a branchable domain error and leaves the
    /// previously durable state unchanged.
    #[tokio::test]
    async fn illegal_live_transitions_are_typed_and_non_mutating() {
        let db = AuditDb::open_in_memory().await.expect("open");
        db.start_live_run(&live_run("typed"))
            .await
            .expect("start run");

        let err = db
            .finish_live_tool_call("typed", 99, &live_call_finish("missing"))
            .await
            .expect_err("missing call");
        assert!(matches!(err, AuditError::ToolCallNotFound { seq: 99, .. }));

        db.start_live_tool_call("typed", &live_call("hylla_gdd_read"))
            .await
            .expect("start call");
        let err = db
            .finish_live_run("typed", &live_run_finish())
            .await
            .expect_err("pending call blocks run finish");
        assert!(matches!(err, AuditError::PendingToolCalls { count: 1, .. }));
        assert_eq!(
            db.run_lifecycle("typed")
                .await
                .expect("query")
                .expect("run")
                .lifecycle,
            RunLifecycle::Running
        );

        let mut invalid = live_call_finish("ignored");
        invalid.result_digest.clear();
        let err = db
            .finish_live_tool_call("typed", 0, &invalid)
            .await
            .expect_err("empty digest");
        assert!(matches!(err, AuditError::InvalidToolCallCompletion { .. }));
        db.finish_live_tool_call("typed", 0, &live_call_finish("done"))
            .await
            .expect("finish call");
        let err = db
            .finish_live_tool_call("typed", 0, &live_call_finish("again"))
            .await
            .expect_err("double finish");
        assert!(matches!(err, AuditError::ToolCallNotPending { .. }));

        db.finish_live_run("typed", &live_run_finish())
            .await
            .expect("finish run");
        let err = db
            .start_live_tool_call("typed", &live_call("too-late"))
            .await
            .expect_err("finished parent");
        assert!(matches!(err, AuditError::RunNotRunning { .. }));
        let err = db
            .finish_live_run("typed", &live_run_finish())
            .await
            .expect_err("double run finish");
        assert!(matches!(err, AuditError::RunNotRunning { .. }));
        let err = db
            .start_live_run(&live_run("typed"))
            .await
            .expect_err("duplicate start");
        assert!(matches!(err, AuditError::RunAlreadyExists { .. }));
    }

    /// A fresh open migrates to the current version and creates exactly the four
    /// audit tables; a corpus/settings db shares NONE of them (distinct db).
    #[tokio::test]
    async fn fresh_open_creates_audit_tables_and_is_distinct() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let tables: Vec<String> = rows(
            &db,
            "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name",
            |row| row.get(0),
        )
        .await;
        assert_eq!(
            tables,
            vec![
                "contributions".to_owned(),
                "gc_log".to_owned(),
                "model_call_bodies".to_owned(),
                "model_calls".to_owned(),
                "runs".to_owned(),
                "tool_calls".to_owned(),
                "workflow_admissions".to_owned(),
                "workflow_audits".to_owned(),
            ]
        );
        // A corpus/settings-shaped db has none of the audit tables — proving
        // audit.db is a separate database, not co-tenanted.
        let corpus = AuditDb::open_in_memory().await.expect("corpus");
        corpus
            .conn()
            .await
            .execute_batch("DROP TABLE runs; DROP TABLE tool_calls; DROP TABLE contributions; DROP TABLE gc_log; CREATE TABLE nodes (id TEXT);")
            .expect("reshape");
        let n: Vec<i64> = rows(
            &corpus,
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('runs','tool_calls','contributions','gc_log')",
            |row| row.get(0),
        )
        .await;
        assert_eq!(n, [0]);
    }

    /// promote writes exactly N tool-call rows + M contribution rows verbatim,
    /// and the report counts equal the input lengths.
    #[tokio::test]
    async fn promote_ingests_verbatim_row_count_equals_input() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let calls: Vec<_> = (0..5).map(call).collect();
        let contribs = vec![contrib("a", 0.6), contrib("b", 0.4)];
        let report = db
            .promote(&run("r1", Some("wf1"), "a", 100), &calls, &contribs)
            .await
            .expect("promote");
        assert_eq!(report.tool_calls_written, 5);
        assert_eq!(report.contributions_written, 2);

        let listed = db.tool_calls("r1", None).await.expect("calls");
        assert!(!listed.truncated);
        assert_eq!(listed.items, calls);

        let got = db.run("r1").await.expect("run").expect("some");
        assert_eq!(got, run("r1", Some("wf1"), "a", 100));
    }

    /// First `promote_if_absent` writes verbatim; a SECOND call with the same
    /// run_id is a no-op that returns the EXISTING counts — no error, no dup rows
    /// (W6a AC4). A strict `promote` of the same id would instead PK-fail, so the
    /// two entrypoints are distinct by design.
    #[tokio::test]
    async fn promote_if_absent_is_idempotent_no_dup_rows_no_error() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let calls: Vec<_> = (0..3).map(call).collect();
        let contribs = vec![contrib("a", 1.0)];

        let first = db
            .promote_if_absent(&run("r1", Some("wf1"), "a", 100), &calls, &contribs)
            .await
            .expect("first");
        assert_eq!(first.tool_calls_written, 3);
        assert_eq!(first.contributions_written, 1);

        // Re-drive with the SAME run_id (crash-retry) => no-op, same counts.
        let second = db
            .promote_if_absent(&run("r1", Some("wf1"), "a", 100), &calls, &contribs)
            .await
            .expect("second is a no-op, not a PK error");
        assert_eq!(second.tool_calls_written, 3, "existing count re-reported");
        assert_eq!(second.contributions_written, 1);

        // No duplicate rows landed.
        let listed = db.tool_calls("r1", None).await.expect("calls");
        assert_eq!(listed.items.len(), 3, "no dup tool_call rows");
        assert_eq!(listed.items, calls);

        // Strict promote of the SAME id now fails loud (exactly-once contract).
        let err = db
            .promote(&run("r1", Some("wf1"), "a", 100), &calls, &contribs)
            .await
            .expect_err("strict promote must PK-fail on dup");
        // SQLITE_CONSTRAINT_PRIMARYKEY: the duplicate id, not some other fault.
        assert!(
            matches!(err, AuditError::Backend(ref backend) if backend.code() == Some((19, 1555))),
            "got {err:?}"
        );
    }

    /// A promote that fails after its run row and first calls went in leaves
    /// NOTHING behind, on either entrypoint: a run with half its call stream
    /// would read as a complete audit record. The handle is left outside any
    /// transaction, so the corrected run then lands whole.
    #[tokio::test]
    async fn a_promote_that_fails_mid_insert_leaves_no_rows() {
        let db = AuditDb::open_in_memory().await.expect("open");
        // The third call repeats a `seq`, so the run row and two calls are
        // already written when the insert is refused.
        let repeated_seq = vec![call(0), call(1), call(1)];
        let stored_rows = |db: AuditDb| async move {
            rows(
                &db,
                "SELECT (SELECT COUNT(*) FROM runs), (SELECT COUNT(*) FROM tool_calls), \
                 (SELECT COUNT(*) FROM contributions)",
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .await
        };

        let strict = db
            .promote(
                &run("strict", None, "a", 1),
                &repeated_seq,
                &[contrib("a", 1.0)],
            )
            .await
            .expect_err("a repeated seq is refused by the tool_calls key");
        // SQLITE_CONSTRAINT_PRIMARYKEY: the repeated seq, not some other fault.
        assert!(
            matches!(strict, AuditError::Backend(ref backend) if backend.code() == Some((19, 1555))),
            "got {strict:?}"
        );
        assert_eq!(stored_rows(db.clone()).await, vec![(0, 0, 0)]);
        assert!(db.run("strict").await.expect("query strict").is_none());

        let retry = db
            .promote_if_absent(
                &run("retry", None, "a", 1),
                &repeated_seq,
                &[contrib("a", 1.0)],
            )
            .await
            .expect_err("a repeated seq is refused by the tool_calls key");
        assert!(
            matches!(retry, AuditError::Backend(ref backend) if backend.code() == Some((19, 1555))),
            "got {retry:?}"
        );
        assert_eq!(stored_rows(db.clone()).await, vec![(0, 0, 0)]);
        assert!(db.run("retry").await.expect("query retry").is_none());

        let calls = vec![call(0), call(1), call(2)];
        let report = db
            .promote(&run("strict", None, "a", 1), &calls, &[contrib("a", 1.0)])
            .await
            .expect("the corrected run promotes after the refusal");
        assert_eq!(report.tool_calls_written, 3);
        assert_eq!(report.contributions_written, 1);
        assert_eq!(stored_rows(db.clone()).await, vec![(1, 3, 1)]);
        assert_eq!(
            db.tool_calls("strict", None).await.expect("calls").items,
            calls
        );
    }

    /// Concurrency contract (W6a MUST-FIX): on the ON-DISK substrate, N tasks
    /// racing `promote_if_absent` for the SAME run_id over a shared `AuditDb` all
    /// succeed (one winner inserts, the rest observe its row and no-op) — never a
    /// "transaction within a transaction" error, never duplicate rows. This is the
    /// real production path (audit.db is a file); the clones take turns on the
    /// handle's one connection.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_same_run_id_promotes_serialize_no_error_no_dup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open file db");

        let calls: Vec<_> = (0..5).map(call).collect();
        let contribs = vec![contrib("a", 1.0)];

        let mut handles = Vec::new();
        for _ in 0..8 {
            let db = db.clone();
            let calls = calls.clone();
            let contribs = contribs.clone();
            handles.push(tokio::spawn(async move {
                db.promote_if_absent(&run("race", Some("wf1"), "a", 100), &calls, &contribs)
                    .await
            }));
        }
        for h in handles {
            let report = h.await.expect("task join").expect("no promote error");
            // Every task — winner or no-op loser — reports the stable durable counts.
            assert_eq!(report.tool_calls_written, 5);
            assert_eq!(report.contributions_written, 1);
        }

        // Exactly ONE set of rows landed despite 8 concurrent drives.
        let listed = db.tool_calls("race", None).await.expect("calls");
        assert_eq!(listed.items.len(), 5, "no duplicate rows under concurrency");
    }

    /// An EMPTY deny declaration survives promote + read as EMPTY and stays
    /// distinguishable from a run that declared nothing. Collapsing the two makes
    /// a full-shell spawn look like a missing field instead of the recorded
    /// choice it must be.
    ///
    /// File-backed and read through a SECOND handle on purpose: a value can
    /// survive on the writer's own connection without ever crossing a durable
    /// boundary.
    #[tokio::test]
    async fn empty_deny_declaration_reads_back_distinct_from_no_declaration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open file db");

        let empty_floor =
            r#"{"deny":[],"allow":[],"args":[],"settings":{},"argv_allow":[],"config_allow":[]}"#;
        let mut declared_empty = run("r-empty", Some("wf1"), "a", 100);
        declared_empty.applied_deny_json = Some(empty_floor.to_owned());
        db.promote(&declared_empty, &[], &[])
            .await
            .expect("promote a run that denied nothing, deliberately");

        let absent = run("r-absent", Some("wf1"), "a", 200);
        assert_eq!(absent.applied_deny_json, None, "this run declares nothing");
        db.promote(&absent, &[], &[])
            .await
            .expect("promote a run carrying no declaration");

        let reader = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("second handle");
        let read_empty = reader
            .run("r-empty")
            .await
            .expect("read")
            .expect("empty row");
        let read_absent = reader
            .run("r-absent")
            .await
            .expect("read")
            .expect("absent row");
        assert_eq!(read_empty.applied_deny_json.as_deref(), Some(empty_floor));
        assert_eq!(read_absent.applied_deny_json, None);
        assert_ne!(
            read_empty.applied_deny_json, read_absent.applied_deny_json,
            "an empty declaration must not read back as no declaration"
        );
    }

    /// GUARD: a non-empty declaration round-trips BYTE-IDENTICAL through the
    /// insert and the read — odd spacing and key order included. A re-serialized
    /// value would record a policy that is not the one applied.
    #[tokio::test]
    async fn non_empty_deny_declaration_round_trips_byte_identical() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open file db");

        let declared =
            r#"{ "ref":"packaging/lagom/deny/enricher.toml" ,  "tools":["Bash","Edit"] }"#;
        let mut promoted = run("r-declared", Some("wf1"), "a", 300);
        promoted.applied_deny_json = Some(declared.to_owned());
        db.promote(&promoted, &[], &[]).await.expect("promote");

        let reader = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("second handle");
        let read = reader.run("r-declared").await.expect("read").expect("row");
        assert_eq!(read.applied_deny_json.as_deref(), Some(declared));
    }

    /// A failed run's reason round-trips through promotion; a run with none reads back `None`.
    #[tokio::test]
    async fn a_failure_detail_round_trips_through_promotion() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let reason = "exit code: 1\nresult: Not logged in";
        let mut failed = run("r-failed", Some("wf1"), "a", 300);
        failed.outcome = "error".to_owned();
        failed.failure_detail = Some(reason.to_owned());
        db.promote(&failed, &[], &[]).await.expect("promote");
        db.promote(&run("r-ok", Some("wf1"), "a", 400), &[], &[])
            .await
            .expect("promote ok");

        let read = db.run("r-failed").await.expect("read").expect("row");
        assert_eq!(read.failure_detail.as_deref(), Some(reason));
        let ok = db.run("r-ok").await.expect("read").expect("row");
        assert_eq!(ok.failure_detail, None);
    }

    /// A run that ended well but that its caller judged failed takes the caller's reason, once;
    /// a second reason, an absent run and a still-running run are refused.
    #[tokio::test]
    async fn a_caller_records_why_a_finished_run_failed_exactly_once() {
        let db = AuditDb::open_in_memory().await.expect("open");
        db.promote(&run("r-ok", Some("wf1"), "a", 400), &[], &[])
            .await
            .expect("promote ok");
        let reason = "the agent finished without an accepted submit\nresult: submitted: true";
        db.record_failure_detail("r-ok", reason)
            .await
            .expect("record");
        let read = db.run("r-ok").await.expect("read").expect("row");
        assert_eq!(read.failure_detail.as_deref(), Some(reason));
        assert_eq!(read.outcome, "ok", "the harness's own outcome is kept");

        assert!(matches!(
            db.record_failure_detail("r-ok", "again").await,
            Err(AuditError::InvalidRunCompletion { .. })
        ));
        let kept = db.run("r-ok").await.expect("read").expect("row");
        assert_eq!(kept.failure_detail.as_deref(), Some(reason));
        assert!(matches!(
            db.record_failure_detail("absent", reason).await,
            Err(AuditError::RunNotFound { .. })
        ));

        db.start_live_run(&LiveRunStart {
            run_id: "live".to_owned(),
            workflow_id: None,
            agent_id: "a".to_owned(),
            run_kind: "mcp-serve".to_owned(),
            step_key: None,
            harness: "h".to_owned(),
            model: String::new(),
            started_ms: 1,
        })
        .await
        .expect("start");
        assert!(matches!(
            db.record_failure_detail("live", reason).await,
            Err(AuditError::InvalidRunCompletion { .. })
        ));
    }

    /// A same-run_id retry with a DIVERGENT `transcript_xxh64` is fail-loud
    /// [`AuditError::PromoteDivergence`], never a stale-count no-op (W6a NIT). A
    /// same-payload retry stays a no-op (covered above).
    #[tokio::test]
    async fn promote_if_absent_diverging_transcript_is_fail_loud() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let calls: Vec<_> = (0..2).map(call).collect();
        db.promote_if_absent(&run("r1", Some("wf1"), "a", 100), &calls, &[])
            .await
            .expect("first");

        let mut divergent = run("r1", Some("wf1"), "a", 100);
        divergent.transcript_xxh64 = "feedface".to_owned(); // != stored "deadbeef"
        let err = db
            .promote_if_absent(&divergent, &calls, &[])
            .await
            .expect_err("divergent transcript must fail loud");
        assert!(
            matches!(err, AuditError::PromoteDivergence { .. }),
            "got {err:?}"
        );
    }

    /// `promote_if_absent` rejects an empty run_id fail-loud, same as `promote`.
    #[tokio::test]
    async fn promote_if_absent_rejects_empty_run_id() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let err = db
            .promote_if_absent(&run("", None, "a", 1), &[], &[])
            .await
            .expect_err("must reject");
        assert!(matches!(err, AuditError::EmptyRunId));
    }

    /// An empty run_id is rejected fail-loud before any write.
    #[tokio::test]
    async fn promote_rejects_empty_run_id() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let err = db
            .promote(&run("", None, "a", 1), &[], &[])
            .await
            .expect_err("must reject");
        assert!(matches!(err, AuditError::EmptyRunId));
    }

    /// Query by workflow / agent / run returns the right runs; an explicit limit
    /// reports truncation without silently dropping rows.
    #[tokio::test]
    async fn query_by_workflow_agent_run_and_limit_truncation() {
        let db = AuditDb::open_in_memory().await.expect("open");
        db.promote(&run("r1", Some("wf1"), "a", 100), &[], &[])
            .await
            .expect("r1");
        db.promote(&run("r2", Some("wf1"), "b", 200), &[], &[])
            .await
            .expect("r2");
        db.promote(&run("r3", Some("wf2"), "a", 300), &[], &[])
            .await
            .expect("r3");

        let wf1 = db.runs_by_workflow("wf1", None).await.expect("wf1");
        assert!(!wf1.truncated);
        let ids: Vec<_> = wf1.items.iter().map(|r| r.run_id.as_str()).collect();
        assert_eq!(ids, vec!["r2", "r1"]); // newest-started first

        let agent_a = db.runs_by_agent("a", None).await.expect("agent a");
        let ids: Vec<_> = agent_a.items.iter().map(|r| r.run_id.as_str()).collect();
        assert_eq!(ids, vec!["r3", "r1"]);

        // Explicit limit smaller than the match set => truncated=true.
        let capped = db.runs_by_agent("a", Some(1)).await.expect("capped");
        assert_eq!(capped.items.len(), 1);
        assert!(capped.truncated);

        assert!(db.run("nope").await.expect("miss").is_none());
    }

    /// A limit no table can reach is still a limit, not an allocation: a caller
    /// passing `usize::MAX` gets every row back, untruncated, where reserving
    /// room for the limit would abort the process before a row is read.
    #[tokio::test]
    async fn a_saturating_limit_returns_every_row_untruncated() {
        let db = AuditDb::open_in_memory().await.expect("open");
        for (id, started) in [("r1", 100), ("r2", 200)] {
            db.promote(&run(id, Some("wf1"), "a", started), &[], &[])
                .await
                .expect("promote");
        }
        let all = db
            .runs_by_agent("a", Some(usize::MAX))
            .await
            .expect("saturating limit");
        let ids: Vec<_> = all.items.iter().map(|r| r.run_id.as_str()).collect();
        assert_eq!(ids, vec!["r2", "r1"]);
        assert!(!all.truncated);
    }

    /// A declared retention window covers the reports audit.db holds too: a report
    /// written before the cutoff goes with the runs it was computed from, a younger
    /// one stays, and a Forever pass keeps both.
    #[tokio::test]
    async fn gc_prunes_workflow_audits_older_than_the_window() {
        use std::time::Duration;
        let db = AuditDb::open_in_memory().await.expect("open");
        for (run_id, created_ms) in [("wr-old", 1_000), ("wr-young", 9_000)] {
            db.record_workflow_audit(&WorkflowAudit {
                created_ms,
                ..workflow_audit(run_id, "{}")
            })
            .await
            .expect("record");
        }

        let kept = db.gc(Retention::Forever, 10_000).await.expect("forever");
        assert_eq!(kept.pruned_workflow_audits, 0);
        assert!(db.workflow_audit("wr-old").await.expect("read").is_some());

        let report = db
            .gc(Retention::Window(Duration::from_millis(2_000)), 10_000)
            .await
            .expect("gc");
        assert_eq!(report.pruned_workflow_audits, 1);
        assert_eq!(db.workflow_audit("wr-old").await.expect("read"), None);
        assert!(db.workflow_audit("wr-young").await.expect("read").is_some());

        // The journal records what each pass removed, reports included.
        let journal: Vec<(String, i64)> = rows(
            &db,
            "SELECT retention, pruned_workflow_audits FROM gc_log ORDER BY gc_id",
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .await;
        assert_eq!(
            journal,
            vec![("forever".to_owned(), 0), ("window_ms:2000".to_owned(), 1)]
        );
    }

    /// gc removes runs older than the window (with their calls), reports exact
    /// counts, and journals the pass; younger runs and a Forever pass survive.
    #[tokio::test]
    async fn gc_prunes_window_reports_and_journals_forever_keeps_all() {
        use std::time::Duration;
        let db = AuditDb::open_in_memory().await.expect("open");
        // Old run ended at t=1_000; young run ended at t=9_000.
        db.promote(&run("old", None, "a", 1_000), &[call(0), call(1)], &[])
            .await
            .expect("old");
        db.promote(&run("young", None, "a", 9_000), &[call(0)], &[])
            .await
            .expect("young");

        // now=10_000, window=2_000ms => cutoff=8_000. old(ended 2_000) pruned;
        // young(ended 10_000) survives.
        let report = db
            .gc(Retention::Window(Duration::from_millis(2_000)), 10_000)
            .await
            .expect("gc");
        assert_eq!(report.pruned_runs, 1);
        assert_eq!(report.pruned_calls, 2);

        assert!(db.run("old").await.expect("q").is_none());
        assert!(db.run("young").await.expect("q").is_some());
        // Pruned run's calls are gone; survivor's remain.
        assert!(
            db.tool_calls("old", None)
                .await
                .expect("c")
                .items
                .is_empty()
        );
        assert_eq!(
            db.tool_calls("young", None).await.expect("c").items.len(),
            1
        );

        // gc_log journaled the window pass with exact counts.
        let journal: Vec<(String, i64, i64)> = rows(
            &db,
            "SELECT retention, pruned_runs, pruned_calls FROM gc_log ORDER BY gc_id",
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .await;
        assert_eq!(journal, [("window_ms:2000".to_owned(), 1, 2)]);

        // Forever prunes nothing but still journals a zero-count pass.
        let fr = db.gc(Retention::Forever, 1_000_000).await.expect("forever");
        assert_eq!(
            fr,
            GcReport {
                pruned_runs: 0,
                pruned_calls: 0,
                pruned_workflow_audits: 0,
            }
        );
        assert!(db.run("young").await.expect("q").is_some());
        let passes: Vec<i64> = rows(&db, "SELECT COUNT(*) FROM gc_log", |row| row.get(0)).await;
        assert_eq!(passes, [2]);
    }

    /// The journal reads back each pass in the order it ran, with the time it was given, its
    /// retention and its exact counts; a limit cuts the list and says so.
    #[tokio::test]
    async fn gc_log_reads_back_each_pass_in_order() {
        use std::time::Duration;
        let db = AuditDb::open_in_memory().await.expect("open");
        db.promote(&run("old", None, "a", 1_000), &[call(0), call(1)], &[])
            .await
            .expect("old");
        db.gc(Retention::Window(Duration::from_millis(2_000)), 10_000)
            .await
            .expect("window");
        db.gc(Retention::Forever, 20_000).await.expect("forever");

        let all = db.gc_log(None).await.expect("journal");
        assert!(!all.truncated);
        assert_eq!(
            all.items,
            [
                GcPass {
                    at_ms: 10_000,
                    retention: "window_ms:2000".to_owned(),
                    pruned_runs: 1,
                    pruned_calls: 2,
                    pruned_workflow_audits: 0,
                    compacted_model_calls: 0,
                    pruned_model_calls: 0,
                },
                GcPass {
                    at_ms: 20_000,
                    retention: "forever".to_owned(),
                    pruned_runs: 0,
                    pruned_calls: 0,
                    pruned_workflow_audits: 0,
                    compacted_model_calls: 0,
                    pruned_model_calls: 0,
                },
            ]
        );
        let first = db.gc_log(Some(1)).await.expect("journal");
        assert!(first.truncated);
        assert_eq!(first.items, all.items[..1]);
    }

    /// A backlog larger than one batch goes in several transactions, each with its own
    /// `gc_log` row and counts, and the pass reports their sum; a young run stays.
    #[tokio::test]
    async fn gc_takes_a_backlog_larger_than_one_batch_in_several_journalled_transactions() {
        let db = AuditDb::open_in_memory().await.expect("open");
        for i in 0..5 {
            db.promote(&run(&format!("old-{i}"), None, "a", 1_000), &[call(0)], &[])
                .await
                .expect("old");
        }
        for i in 0..3 {
            db.record_workflow_audit(&WorkflowAudit {
                created_ms: 1_000,
                ..workflow_audit(&format!("wr-{i}"), "{}")
            })
            .await
            .expect("report");
        }
        db.promote(&run("young", None, "a", 9_000), &[call(0)], &[])
            .await
            .expect("young");

        let report = db
            .gc_in_batches(
                Retention::Window(Duration::from_millis(2_000)),
                10_000,
                2,
                false,
            )
            .await
            .expect("gc");

        assert_eq!(
            report,
            GcReport {
                pruned_runs: 5,
                pruned_calls: 5,
                pruned_workflow_audits: 3,
            }
        );
        let batches: Vec<(u64, u64, u64)> = db
            .gc_log(None)
            .await
            .expect("journal")
            .items
            .iter()
            .map(|pass| {
                (
                    pass.pruned_runs,
                    pass.pruned_calls,
                    pass.pruned_workflow_audits,
                )
            })
            .collect();
        assert_eq!(batches, [(2, 2, 2), (2, 2, 1), (1, 1, 0)]);
        assert!(db.run("young").await.expect("read").is_some());
    }

    #[tokio::test]
    async fn scheduled_retention_keeps_open_runs_and_rechecks_candidates_across_batches() {
        let db = AuditDb::open_in_memory().await.expect("open");
        for (id, start, open) in [
            ("a", 1_000, false),
            ("b", 1_000, false),
            ("c", 1_000, false),
            ("d", 1_000, false),
            ("e", 1_000, false),
            ("open", 1_000, true),
            ("young", 9_000, false),
        ] {
            let mut meta = run(id, None, "agent", start);
            if open {
                meta.ended_ms = None;
            }
            db.promote(&meta, &[call(0)], &[contrib(id, 1.0)])
                .await
                .expect("seed run and children");
        }
        // At the first batch boundary, the next two candidate IDs now denote open runs.
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER reopen_candidates AFTER INSERT ON gc_log BEGIN
                 UPDATE runs SET ended_at = NULL WHERE run_id IN ('c', 'd'); END;",
            )
            .seal()
        })
        .await
        .expect("install deterministic interleaving");

        let report = db
            .gc_in_batches(Retention::Window(Duration::from_secs(2)), 10_000, 2, true)
            .await
            .expect("scheduled pass");
        assert_eq!((report.pruned_runs, report.pruned_calls), (3, 3));
        let journal = db.gc_log(None).await.expect("journal");
        let counts: Vec<_> = journal.items.iter().map(|p| p.pruned_runs).collect();
        assert_eq!(counts, [2, 0, 1]);
        for id in ["c", "d", "open", "young"] {
            assert!(db.run(id).await.expect("read run").is_some(), "{id}");
            assert_eq!(db.tool_calls(id, None).await.expect("calls").items.len(), 1);
        }
        let kept: Vec<String> = rows(
            &db,
            "SELECT run_id FROM contributions ORDER BY run_id",
            |row| row.get(0),
        )
        .await;
        assert_eq!(kept, ["c", "d", "open", "young"]);
    }

    fn model_start(call_id: &str, started_ms: i64) -> ModelCallStart {
        ModelCallStart {
            call_id: call_id.to_owned(),
            label: "api".to_owned(),
            run_id: None,
            workflow_run_id: None,
            step_key: None,
            item_id: None,
            attempt: None,
            round: None,
            provider: "local".to_owned(),
            model: "m".to_owned(),
            endpoint: "chat/completions".to_owned(),
            started_ms,
            request_body: "{}".to_owned(),
            request_xxh64: "00aa".to_owned(),
        }
    }

    /// A model call backlog larger than one batch goes in several transactions, each with its
    /// own `gc_log` row: calls are removed first, and compaction starts once none is left to
    /// remove, so no call is counted both ways.
    #[tokio::test]
    async fn gc_model_calls_takes_a_backlog_larger_than_one_batch_in_several_transactions() {
        let db = AuditDb::open_in_memory().await.expect("open");
        for (prefix, started_ms) in [("gone", 1_000), ("compacted", 5_000), ("kept", 9_000)] {
            for i in 0..3 {
                db.begin_model_call(&model_start(&format!("{prefix}-{i}"), started_ms))
                    .await
                    .expect("call");
            }
        }
        let retention = ModelCallRetention {
            compact_after: Duration::from_millis(4_000),
            delete_after: Some(Duration::from_millis(8_000)),
        };

        let report = db
            .gc_model_calls_in_batches(retention, 10_000, 2)
            .await
            .expect("gc");

        assert_eq!(
            report,
            ModelCallGcReport {
                compacted_model_calls: 3,
                pruned_model_calls: 3,
            }
        );
        let batches: Vec<(u64, u64)> = db
            .gc_log(None)
            .await
            .expect("journal")
            .items
            .iter()
            .map(|pass| (pass.pruned_model_calls, pass.compacted_model_calls))
            .collect();
        assert_eq!(batches, [(2, 0), (1, 2), (0, 1)]);
        for i in 0..3 {
            for (prefix, kept_bodies) in [("compacted", false), ("kept", true)] {
                let read = db
                    .model_call_bodies(&format!("{prefix}-{i}"))
                    .await
                    .expect("read");
                assert_eq!(
                    matches!(read, ModelCallBodiesRead::Stored(_)),
                    kept_bodies,
                    "{prefix}-{i}: {read:?}"
                );
            }
        }
    }

    /// An open run ages from its newest tool call, or from its start when it has none; a closed
    /// run ages from its end. So a live run that works is kept and goes on recording, and a run
    /// whose server was killed goes once its last call is older than the window.
    #[tokio::test]
    async fn gc_ages_an_open_run_from_its_newest_call_else_its_start_and_a_closed_run_from_its_end()
    {
        // The cutoff is 49_000.
        const NOW: i64 = 51_000;
        let window = Retention::Window(Duration::from_millis(2_000));
        for (case, started_ms, calls_at, ended_ms, kept) in [
            (
                "open, newest call in the window",
                10_000,
                vec![12_000, 50_000],
                None,
                true,
            ),
            (
                "open, newest call before the window",
                10_000,
                vec![12_000, 13_000],
                None,
                false,
            ),
            (
                "open, no call, started in the window",
                50_000,
                vec![],
                None,
                true,
            ),
            (
                "open, no call, started before the window",
                10_000,
                vec![],
                None,
                false,
            ),
            (
                "closed in the window, its call before it",
                10_000,
                vec![12_000],
                Some(50_000),
                true,
            ),
            (
                "closed before the window",
                10_000,
                vec![12_000],
                Some(20_000),
                false,
            ),
        ] {
            let db = AuditDb::open_in_memory().await.expect("open");
            db.start_live_run(&LiveRunStart {
                started_ms,
                ..live_run("r")
            })
            .await
            .expect("start");
            for ts_ms in &calls_at {
                let started = db
                    .start_live_tool_call(
                        "r",
                        &LiveToolCallStart {
                            ts_ms: *ts_ms,
                            ..live_call("t")
                        },
                    )
                    .await
                    .expect("call");
                db.finish_live_tool_call("r", started.record.seq, &live_call_finish("d"))
                    .await
                    .expect("finish call");
            }
            if let Some(ended_ms) = ended_ms {
                db.finish_live_run(
                    "r",
                    &LiveRunFinish {
                        ended_ms,
                        ..live_run_finish()
                    },
                )
                .await
                .expect("finish run");
            }

            let report = db.gc(window.clone(), NOW).await.expect("gc");

            let calls = u64::try_from(calls_at.len()).expect("small");
            let want = if kept { (0, 0) } else { (1, calls) };
            assert_eq!((report.pruned_runs, report.pruned_calls), want, "{case}");
            assert_eq!(db.run("r").await.expect("read").is_some(), kept, "{case}");
            if kept && ended_ms.is_none() {
                db.start_live_tool_call("r", &live_call("after"))
                    .await
                    .unwrap_or_else(|e| panic!("{case}: the kept live run takes a call: {e}"));
            }
        }
    }

    /// Migration is idempotent across re-opens and a future version is rejected.
    #[tokio::test]
    async fn migration_idempotent_and_future_version_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        db.promote(&run("r1", None, "a", 1), &[], &[])
            .await
            .expect("write");
        // Re-open: idempotent no-op, data preserved.
        let db2 = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("reopen");
        assert!(db2.run("r1").await.expect("q").is_some());

        // Future version => fail-loud.
        let mem = AuditDb::open_in_memory().await.expect("mem");
        let mut conn = mem.conn().await;
        conn.execute_batch("PRAGMA user_version = 999")
            .expect("bump");
        let err = crate::migrate::migrate(&mut conn).expect_err("reject");
        assert!(
            matches!(
                err,
                AuditError::UnsupportedSchemaVersion {
                    found: 999,
                    supported
                } if supported == SCHEMA_VERSION
            ),
            "got {err:?}"
        );
    }

    /// AC1: an out-of-range `pct` (a percent-scaled leak, negative, or NaN /
    /// infinite) is rejected fail-loud [`AuditError::PctOutOfRange`] with ZERO
    /// rows written — validated before any DB work.
    #[tokio::test]
    async fn contribution_pct_out_of_range_is_fail_loud_zero_rows() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let calls: Vec<_> = (0..3).map(call).collect();
        // 1.5 = a fusion percent (0..100) leaking in unconverted, not a fraction.
        let err = db
            .promote(
                &run("r1", Some("wf1"), "a", 100),
                &calls,
                &[contrib("a", 1.5)],
            )
            .await
            .expect_err("out-of-range pct must fail loud");
        assert!(
            matches!(err, AuditError::PctOutOfRange { .. }),
            "got {err:?}"
        );

        // Fail-loud BEFORE any write: no run, no tool_calls, no contributions.
        assert!(
            db.run("r1").await.expect("q").is_none(),
            "zero rows written"
        );
        for table in ["tool_calls", "contributions"] {
            let n: Vec<i64> = rows(&db, &format!("SELECT COUNT(*) FROM {table}"), |row| {
                row.get(0)
            })
            .await;
            assert_eq!(n, [0], "{table} must be empty");
        }

        // Negative and non-finite values are equally out of range.
        for bad in [-0.1_f64, f64::NAN, f64::INFINITY] {
            let e = db
                .promote(&run("r2", None, "a", 1), &[], &[contrib("a", bad)])
                .await
                .expect_err("bad pct");
            assert!(matches!(e, AuditError::PctOutOfRange { .. }), "got {e:?}");
        }

        // promote_if_absent validates the input too (fail-loud before any DB work).
        let e = db
            .promote_if_absent(&run("r3", None, "a", 1), &[], &[contrib("a", 42.0)])
            .await
            .expect_err("out-of-range pct must fail loud");
        assert!(matches!(e, AuditError::PctOutOfRange { .. }), "got {e:?}");
    }

    /// AC2: `pct` at the fraction bounds (0.0, 1.0) and interior round-trips
    /// verbatim.
    #[tokio::test]
    async fn contribution_pct_in_range_round_trips() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let contribs = vec![contrib("a", 0.0), contrib("b", 1.0), contrib("c", 0.375)];
        db.promote(&run("r1", Some("wf1"), "a", 100), &[], &contribs)
            .await
            .expect("promote in-range fractions");

        let got: Vec<(String, f64)> = rows(
            &db,
            "SELECT agent_id, pct FROM contributions ORDER BY agent_id",
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .await;
        assert_eq!(
            got,
            vec![
                ("a".to_owned(), 0.0),
                ("b".to_owned(), 1.0),
                ("c".to_owned(), 0.375),
            ]
        );
    }

    /// AC3: the `contributions` DDL carries the fraction CHECK; a raw INSERT that
    /// violates it is refused by SQLite (storage-layer defense-in-depth behind the
    /// Rust check).
    #[tokio::test]
    async fn contributions_ddl_carries_pct_fraction_check() {
        let db = AuditDb::open_in_memory().await.expect("open");
        let ddl: Vec<String> = rows(
            &db,
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='contributions'",
            |row| row.get(0),
        )
        .await;
        let [sql] = ddl.as_slice() else {
            panic!("one contributions table, got {ddl:?}");
        };
        let norm = sql.to_lowercase();
        assert!(norm.contains("check"), "no CHECK in {sql}");
        assert!(
            norm.contains("pct >= 0") && norm.contains("pct <= 1"),
            "CHECK not the fraction bound: {sql}"
        );

        // The CHECK actually enforces at the storage layer.
        let e = db
            .conn()
            .await
            .execute(
                "INSERT INTO contributions (run_id, region_anchor_xxh64, agent_id, pct) \
                 VALUES ('x', 'h', 'a', 2.0)",
                (),
            )
            .map_err(AuditError::from)
            .expect_err("DDL CHECK must reject out-of-range pct");
        // SQLITE_CONSTRAINT_CHECK: the fraction bound, not some other fault.
        assert!(
            matches!(e, AuditError::Backend(ref backend) if backend.code() == Some((19, 275))),
            "got {e:?}"
        );
    }

    /// AC4: a pre-existing v1 db (no CHECK) migrates to v2 — the CHECK lands and
    /// in-range rows are preserved (additive table-rebuild migration).
    #[tokio::test]
    async fn v1_db_migrates_to_v2_adds_check_preserves_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");

        // Hand-build a v1-shaped db: DDL_V1 + stamp user_version=1 + an in-range row.
        {
            let conn = Connection::open(path.as_std_path()).expect("build v1");
            conn.execute_batch(crate::migrate::DDL_V1).expect("ddl v1");
            conn.execute_batch("PRAGMA user_version = 1")
                .expect("stamp v1");
            conn.execute(
                "INSERT INTO contributions (run_id, step_key, region_anchor_xxh64, agent_id, pct) \
                 VALUES ('r1', 's1', 'cafe', 'a', 0.42)",
                (),
            )
            .expect("seed row");
        }

        // Open through AuditDb: migrates 1 -> SCHEMA_VERSION, i.e. THROUGH v2. The
        // subject stays the v2 `pct` CHECK; the stamp lands at the current version.
        let _db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open + migrate from v1");

        // Verify on a fresh raw connection to the same file.
        let conn = Connection::open(path.as_std_path()).expect("reopen");
        assert_eq!(
            conn.query_row("PRAGMA user_version", (), |row| row.get::<_, i64>(0))
                .expect("ver"),
            SCHEMA_VERSION,
            "migrated past v2 to the current SCHEMA_VERSION"
        );
        assert_eq!(
            query_all(
                &conn,
                "SELECT pct FROM contributions WHERE run_id = 'r1'",
                (),
                |row| row.get::<_, f64>(0)
            )
            .expect("q row"),
            [0.42],
            "pre-existing in-range row preserved"
        );
        // CHECK now enforced on the migrated table.
        let e = conn
            .execute(
                "INSERT INTO contributions (run_id, region_anchor_xxh64, agent_id, pct) \
                 VALUES ('r2', 'h', 'a', 5.0)",
                (),
            )
            .map_err(AuditError::from)
            .expect_err("post-migration CHECK must reject out-of-range");
        // SQLITE_CONSTRAINT_CHECK: the fraction bound, not some other fault.
        assert!(
            matches!(e, AuditError::Backend(ref backend) if backend.code() == Some((19, 275))),
            "got {e:?}"
        );
    }

    /// Reads one admission back verbatim through a SECOND connection to the
    /// store's file, so the row read is the one on disk (never `:memory:` — an
    /// in-memory suite proves nothing about a real on-disk row).
    fn admission_row(dir: &tempfile::TempDir, id: &str) -> Option<AdmissionRecord> {
        Connection::open(dir.path().join("audit.db"))
            .expect("second connection")
            .query_row(
                "SELECT workflow_run_id, root_workflow_run_id, parent_workflow_run_id, \
                 parent_agent_run_id, depth, definition_ancestry, capability_hash, created_at, \
                 artifact_id, branch, snapshot \
                 FROM workflow_admissions WHERE workflow_run_id = ?1",
                [id],
                // Decoded here, by position, so the production decoder is not
                // its own oracle.
                |row| {
                    let created_at: String = row.get(7)?;
                    Ok(AdmissionRecord {
                        workflow_run_id: row.get(0)?,
                        root_workflow_run_id: row.get(1)?,
                        parent_workflow_run_id: row.get(2)?,
                        parent_agent_run_id: row.get(3)?,
                        depth: row.get(4)?,
                        definition_ancestry: row.get(5)?,
                        capability_hash: row.get(6)?,
                        created_ms: hylla_sqlite::utc::parse_ms(&created_at)
                            .expect("a stored admission time"),
                        artifact_id: row.get(8)?,
                        branch: row.get(9)?,
                        snapshot: row.get(10)?,
                    })
                },
            )
            .optional()
            .expect("query")
    }

    fn admission(id: &str, depth: i64) -> AdmissionRecord {
        AdmissionRecord {
            workflow_run_id: id.to_owned(),
            root_workflow_run_id: "wf-root".to_owned(),
            parent_workflow_run_id: Some("wf-parent".to_owned()),
            parent_agent_run_id: Some("agent-parent".to_owned()),
            depth,
            definition_ancestry: r#"["def-root","def-child"]"#.to_owned(),
            capability_hash: "xxh64:abc123".to_owned(),
            created_ms: 1_700_000_000_000,
            artifact_id: "art-1".to_owned(),
            branch: "feature/scoped".to_owned(),
            snapshot: 17,
        }
    }

    async fn file_db(dir: &tempfile::TempDir) -> AuditDb {
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open file db")
    }

    /// One row lands and every field round-trips byte-equal, ancestry included
    /// (valid JSON, stored verbatim).
    #[tokio::test]
    async fn record_admission_persists_every_field_verbatim() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        let rec = admission("wf-1", 2);
        db.record_admission(&rec).await.expect("admit");
        assert_eq!(admission_row(&dir, "wf-1").as_ref(), Some(&rec));
        // Ancestry round-trips as JSON the SQLite json1 layer itself can parse
        // (no serde_json dep here); two elements, in order.
        let ancestry: Vec<(i64, String)> = rows(
            &db,
            "SELECT json_array_length(definition_ancestry), \
             json_extract(definition_ancestry, '$[0]') FROM workflow_admissions",
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .await;
        assert_eq!(ancestry, [(2, "def-root".to_owned())]);
    }

    /// A blank scope column is refused BEFORE any write. `NOT NULL` cannot see
    /// `""`, and a stored `""` would be admitted against a request carrying `""`
    /// (equality on this column), so this boundary check is what keeps that pair
    /// off disk. What admit compares and on which arm:
    /// crates/hylla-runtime/src/admission.rs, `admit`'s docstring.
    #[tokio::test]
    async fn blank_scope_column_is_refused_with_zero_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        for (column, mutate) in [
            ("artifact_id", 0usize),
            ("branch", 1usize),
            // Whitespace is blank: a scope of " " pins nothing.
            ("artifact_id", 2usize),
        ] {
            let mut rec = admission("wf-blank", 0);
            match mutate {
                0 => rec.artifact_id = String::new(),
                1 => rec.branch = String::new(),
                _ => rec.artifact_id = "   ".to_owned(),
            }
            let err = db.record_admission(&rec).await.expect_err("blank scope");
            assert!(
                matches!(err, AuditError::EmptyAdmissionScope { column: ref c } if c == column),
                "expected {column} refusal, got {err:?}"
            );
        }
        assert!(admission_row(&dir, "wf-blank").is_none());
    }

    /// A padded `workflow_run_id` is refused where the run identity enters.
    /// Downstream it is composed into a work-card key, which refuses MID-RUN
    /// naming a key nobody wrote; here the refusal names the id as given.
    #[tokio::test]
    async fn padded_run_id_is_refused_with_zero_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        for padded in [" wf-pad", "wf-pad ", " wf-pad ", "wf-pad\t", "\nwf-pad"] {
            let rec = admission(padded, 0);
            let err = db.record_admission(&rec).await.expect_err("padded run id");
            assert!(
                matches!(err, AuditError::PaddedRunId { ref run_id } if run_id == padded),
                "expected a padded refusal naming {padded:?}, got {err:?}"
            );
            assert!(admission_row(&dir, padded).is_none());
        }
    }

    /// A replayed `workflow_run_id` is typed-rejected AND leaves the durable row
    /// untouched — a silent upsert would let a replayed capability rewrite its own
    /// lineage (fail-closed security record).
    #[tokio::test]
    async fn duplicate_admission_is_rejected_without_overwriting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        let first = admission("wf-1", 2);
        db.record_admission(&first).await.expect("first");

        let mut replay = admission("wf-1", 9);
        replay.capability_hash = "xxh64:ATTACKER".to_owned();
        replay.root_workflow_run_id = "wf-other-root".to_owned();
        let err = db.record_admission(&replay).await.expect_err("duplicate");
        assert!(
            matches!(err, AuditError::RunAlreadyExists { ref run_id } if run_id == "wf-1"),
            "typed duplicate error, got {err:?}"
        );
        assert_eq!(
            admission_row(&dir, "wf-1").as_ref(),
            Some(&first),
            "stored lineage must be byte-identical to the first admission"
        );
    }

    /// `depth` is stored data: 4096 reaches disk and reads back unchanged, so
    /// neither this write path nor the `INTEGER` column caps below it.
    #[tokio::test]
    async fn deep_admission_is_accepted_no_compiled_in_ceiling() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        db.record_admission(&admission("wf-deep", 4096))
            .await
            .expect("deep lineage accepted");
        assert_eq!(admission_row(&dir, "wf-deep").expect("row").depth, 4096);
    }

    /// Lineage written through the production writer reads back byte-equal by
    /// capability hash, and an unbound hash is `Absent` rather than a nearby row.
    #[tokio::test]
    async fn admission_round_trips_by_capability_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        let mut other = admission("wf-2", 3);
        other.capability_hash = "xxh64:other".to_owned();
        let wanted = admission("wf-1", 2);
        db.record_admission(&wanted).await.expect("admit wanted");
        db.record_admission(&other).await.expect("admit other");

        assert_eq!(
            db.admission_by_capability_hash(&wanted.capability_hash)
                .await
                .expect("lookup"),
            AdmissionLineage::Unique(wanted)
        );
        assert_eq!(
            db.admission_by_capability_hash("xxh64:never-admitted")
                .await
                .expect("lookup"),
            AdmissionLineage::Absent
        );
    }

    /// A run's own admission is found by its id, and its lineage by its root:
    /// depth-then-id order, a foreign root excluded, the root row included.
    #[tokio::test]
    async fn admission_reads_by_run_id_and_by_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        let mut root = admission("wf-root", 0);
        root.parent_workflow_run_id = None;
        root.parent_agent_run_id = None;
        let deeper = admission("wf-a", 2);
        let child = admission("wf-z", 1);
        let mut foreign = admission("wf-foreign", 1);
        foreign.root_workflow_run_id = "wf-other-root".to_owned();
        for row in [&deeper, &foreign, &child, &root] {
            db.record_admission(row).await.expect("admit");
        }

        assert_eq!(
            db.admission_by_run_id("wf-z").await.expect("by id"),
            Some(child.clone())
        );
        assert_eq!(
            db.admission_by_run_id("wf-none").await.expect("by id"),
            None
        );
        assert_eq!(
            db.admissions_under_root("wf-root").await.expect("lineage"),
            vec![root, child, deeper]
        );
        assert!(
            db.admissions_under_root("wf-none")
                .await
                .expect("lineage")
                .is_empty()
        );
    }

    /// The hash column has no `UNIQUE` constraint, so two runs CAN bind one hash:
    /// the lookup must refuse with every colliding identity, never pick a row.
    #[tokio::test]
    async fn colliding_capability_hash_is_typed_refusal_not_first_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        db.record_admission(&admission("wf-b", 1))
            .await
            .expect("first");
        db.record_admission(&admission("wf-a", 2))
            .await
            .expect("second");

        let lineage = db
            .admission_by_capability_hash("xxh64:abc123")
            .await
            .expect("lookup");
        assert_eq!(
            lineage,
            AdmissionLineage::Ambiguous {
                workflow_run_ids: vec!["wf-a".to_owned(), "wf-b".to_owned()],
            },
            "both identities reported, no arbitrary winner"
        );
    }

    /// A promoted agent run names the WORKFLOW run that spawned it and the bytes
    /// it produced; the lookup by workflow run returns exactly that run's agents,
    /// never another run's, never a standalone one.
    #[tokio::test]
    async fn runs_are_found_by_the_workflow_run_that_spawned_them() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        let db = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        let spawned = |id: &str, workflow_run: Option<&str>, bytes: Option<i64>, started: i64| {
            let mut meta = run(id, Some("wf-shared"), &format!("agent-{id}"), started);
            meta.workflow_run_id = workflow_run.map(str::to_owned);
            meta.output_bytes = bytes;
            meta
        };
        let first = spawned("r-a", Some("wr-1"), Some(12), 1);
        let second = spawned("r-b", Some("wr-1"), Some(0), 2);
        let other_run = spawned("r-c", Some("wr-2"), Some(5), 3);
        let standalone = spawned("r-d", None, None, 4);
        for meta in [&first, &second, &other_run, &standalone] {
            db.promote(meta, &[], &[]).await.expect("promote");
        }

        let reopened = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("reopen");
        let found = reopened
            .runs_by_workflow_run("wr-1", None)
            .await
            .expect("lookup");
        assert!(!found.truncated);
        assert_eq!(found.items, vec![first, second]);
        assert_eq!(
            reopened.run("r-d").await.expect("read"),
            Some(standalone),
            "a run that names no workflow run reads back with none"
        );
    }

    /// Produced bytes are a count: a negative one is refused and nothing lands.
    #[tokio::test]
    async fn a_negative_output_byte_count_is_refused() {
        let db = AuditDb::open_in_memory().await.expect("audit");
        let mut meta = run("r-neg", Some("wf"), "a", 1);
        meta.workflow_run_id = Some("wr".to_owned());
        meta.output_bytes = Some(-1);
        assert!(matches!(
            db.promote(&meta, &[], &[]).await,
            Err(AuditError::InvalidRunCompletion { .. })
        ));
        assert_eq!(db.run("r-neg").await.expect("read"), None);
    }

    fn workflow_audit(run_id: &str, report_json: &str) -> WorkflowAudit {
        WorkflowAudit {
            workflow_run_id: run_id.to_owned(),
            workflow_id: "wf-audited".to_owned(),
            created_ms: 7_000,
            report_json: report_json.to_owned(),
        }
    }

    /// A finished run's report survives a reopen of the FILE byte for byte, and a
    /// run with no report reads as absent rather than as an empty one.
    #[tokio::test]
    async fn a_workflow_audit_survives_a_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        let report = r#"{"contributions":[{"agent_id":"a","pct":100.0}]}"#;
        AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open")
            .record_workflow_audit(&workflow_audit("wf-run-1", report))
            .await
            .expect("record");

        let reopened = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("reopen");
        assert_eq!(
            reopened.workflow_audit("wf-run-1").await.expect("read"),
            Some(workflow_audit("wf-run-1", report))
        );
        assert_eq!(
            reopened.workflow_audit("wf-run-2").await.expect("read"),
            None
        );
    }

    /// A run is audited once. A second report for it is refused and the first
    /// stays exactly as written.
    #[tokio::test]
    async fn a_second_audit_of_one_run_is_refused_and_the_first_kept() {
        let db = AuditDb::open_in_memory().await.expect("audit");
        db.record_workflow_audit(&workflow_audit("wf-run", r#"{"v":1}"#))
            .await
            .expect("first");
        let err = db
            .record_workflow_audit(&workflow_audit("wf-run", r#"{"v":2}"#))
            .await
            .expect_err("a second report for one run");
        assert!(
            matches!(&err, AuditError::WorkflowAuditExists { workflow_run_id } if workflow_run_id == "wf-run"),
            "{err:?}"
        );
        assert_eq!(
            db.workflow_audit("wf-run")
                .await
                .expect("read")
                .map(|a| a.report_json),
            Some(r#"{"v":1}"#.to_owned())
        );
    }

    /// The report column holds JSON only; a blank or padded run id names no run,
    /// and a blank definition id no definition. Every refusal writes nothing.
    #[tokio::test]
    async fn a_workflow_audit_refuses_a_bad_run_id_or_non_json() {
        let db = AuditDb::open_in_memory().await.expect("audit");
        assert!(matches!(
            db.record_workflow_audit(&workflow_audit("  ", "{}")).await,
            Err(AuditError::EmptyRunId)
        ));
        assert!(matches!(
            db.record_workflow_audit(&workflow_audit(" wf-run", "{}"))
                .await,
            Err(AuditError::PaddedRunId { .. })
        ));
        // SQLITE_CONSTRAINT_CHECK: the report column's JSON check refused it.
        assert!(matches!(
            db.record_workflow_audit(&workflow_audit("wf-run", "not json"))
                .await,
            Err(AuditError::Backend(ref backend)) if backend.code() == Some((19, 275))
        ));
        assert!(matches!(
            db.record_workflow_audit(&WorkflowAudit {
                workflow_id: " ".to_owned(),
                ..workflow_audit("wf-run", "{}")
            })
            .await,
            Err(AuditError::EmptyWorkflowId)
        ));
        assert_eq!(db.workflow_audit("wf-run").await.expect("read"), None);
    }
}
