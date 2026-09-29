//! `audit.db` — the durable audit store (SPEC INV-213): the tool-call audit
//! stream for every hylla-spawned agent. Ground truth for honesty checks —
//! a rundir transcript promotes here on run completion, then queried per
//! workflow / agent / run, and aged out by a settable retention window.
//!
//! Deliberately a *direct* [`libsql`] client, NOT the corpus `Storage` trait:
//! audit.db is single-implementation, has no versioned-graph / time-travel
//! semantics, and shares none of the ChangeSet write model — reusing the port
//! would be ceremony YAGNI forbids (HYLLA.md §3). The path is resolved by
//! `hylla-config` ([`hylla_config::DataDirs::audit_db`], sole path authority);
//! this crate is handed a concrete file path and owns only schema + typed
//! promote / query / gc over it.
//!
//! Layout:
//! - [`AuditDb::open`] opens/creates the file and migrates to
//!   [`SCHEMA_VERSION`] (future-version = fail-loud).
//! - [`AuditDb::promote`] verbatim-ingests one finished run + its tool-call
//!   stream + contributions in ONE transaction (row count == input length).
//! - Query reads are cursor-drained ([`Listing`], SPEC INV-003 NO SILENT
//!   CAPS): limit-less reads drain fully, an explicit `limit` reports truncation.
//! - [`AuditDb::gc`] prunes by retention window and REPORTS what it removed
//!   ([`GcReport`]), journaling every pass to `gc_log` — never a silent cap.
//! - This crate reads no clock: all timestamps (`*_ms`, `now_ms`) are
//!   caller-supplied, keeping tests deterministic and time policy external.

mod error;
mod migrate;
mod model;

pub use error::{AuditError, BackendError};

use error::SealDriverError;
pub use migrate::SCHEMA_VERSION;
pub use model::{
    AdmissionLineage, AdmissionRecord, Contribution, DEFAULT_RETENTION_DAYS, GcReport,
    LifecycleRun, LifecycleToolCall, Listing, LiveRunFinish, LiveRunStart, LiveToolCallFinish,
    LiveToolCallStart, PromoteReport, Retention, RunLifecycle, RunMeta, ToolCallLifecycle,
    ToolCallRecord, WorkflowAudit,
};

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8Path;
use libsql::{Builder, Connection, Database, TransactionBehavior, Value, params};

/// Per-connection SQLite busy timeout for the on-disk path: a concurrent writer
/// that finds the write lock held WAITS up to this long (retrying) instead of
/// erroring `SQLITE_BUSY` immediately. This is what makes two concurrent
/// [`AuditDb::promote_if_absent`] retries of the same run serialize cleanly (see
/// [`Db::File`]) rather than the loser bombing out.
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// Existing non-null columns encode a live run without schema growth.
const RUNNING_OUTCOME: &str = "running";
const RUNNING_USAGE_JSON: &str = "{}";
const RUNNING_TRANSCRIPT_XXH64: &str = "";

/// Existing non-null result columns encode durable pre-dispatch intent.
const PENDING_RESULT_DIGEST: &str = "";
const PENDING_RESULT_BYTES: i64 = -1;

/// The connection-acquisition strategy behind an [`AuditDb`]. Two variants because
/// the concurrency-safety mechanism differs by substrate — a single shared
/// [`libsql::Connection`] is NOT safe to drive from concurrent tasks (a second
/// `BEGIN IMMEDIATE` on the same sqlite session errors "cannot start a transaction
/// within a transaction", and concurrent statement execution corrupts session
/// state), so the production path never shares one.
enum Db {
    /// Sequential in-memory TEST substrate. A libsql `:memory:` database is
    /// PRIVATE per sqlite handle (`sqlite3_open_v2(":memory:")` opens fresh
    /// storage each `connect()`), so per-call connections could not share state —
    /// memory therefore keeps ONE connection. Tests never drive it concurrently,
    /// so the shared-connection hazard does not apply here; production uses
    /// [`Db::File`].
    Memory(Connection),
    /// On-disk `audit.db` (production, SPEC INV-213). A FRESH connection is opened
    /// per operation so concurrent callers each get an independent sqlite session
    /// — no shared-session hazard. Concurrent writers serialize via SQLite file
    /// locking + [`BUSY_TIMEOUT`]: the loser of a `BEGIN IMMEDIATE` race waits for
    /// the winner to commit, then observes the winner's row (idempotent no-op),
    /// never a "transaction within a transaction" error.
    File(Arc<Database>),
}

/// Handle to an open `audit.db`. Cheap to [`Clone`] (an `Arc`/`Connection` handle,
/// no duplicated storage) so it is freely shareable across concurrent run
/// completions.
#[derive(Clone)]
pub struct AuditDb {
    db: Arc<Db>,
}

impl AuditDb {
    /// Opens (creating if absent) the `audit.db` at `path` and migrates it up to
    /// [`SCHEMA_VERSION`]. Idempotent across re-opens; a file newer than this
    /// build fails loudly ([`AuditError::UnsupportedSchemaVersion`]).
    ///
    /// # Errors
    /// Driver failures opening the file, or any migration failure (including an
    /// unsupported on-disk schema version).
    pub async fn open(path: impl AsRef<Utf8Path>) -> Result<Self, AuditError> {
        let db = Builder::new_local(path.as_ref().as_std_path())
            .build()
            .await
            .seal()?;
        // Migrate on a throwaway connection; the durable schema is shared by every
        // per-operation connection opened later against the same file. It waits on
        // a rival process's file lock like every other connection: several
        // processes open this file at once whenever agents start together.
        let conn = db.connect().seal()?;
        conn.busy_timeout(BUSY_TIMEOUT).seal()?;
        migrate::migrate(&conn).await?;
        Ok(Self {
            db: Arc::new(Db::File(Arc::new(db))),
        })
    }

    /// Opens a purely in-memory `audit.db` (sequential test substrate; nothing
    /// survives drop). Runs the same migrations as [`AuditDb::open`]. Keeps ONE
    /// connection (see [`Db::Memory`]) — the concurrency-safe per-call model is the
    /// on-disk [`AuditDb::open`] path.
    ///
    /// # Errors
    /// Driver or migration failures.
    pub async fn open_in_memory() -> Result<Self, AuditError> {
        let db = Builder::new_local(":memory:").build().await.seal()?;
        let conn = db.connect().seal()?;
        migrate::migrate(&conn).await?;
        Ok(Self {
            db: Arc::new(Db::Memory(conn)),
        })
    }

    /// Acquire a connection for one operation. Memory returns its shared
    /// connection (cheap `Arc` clone); File opens a FRESH sqlite session with
    /// [`BUSY_TIMEOUT`] set so concurrent writers serialize by waiting on the file
    /// lock instead of racing on one shared session (the concurrency-safety
    /// contract for [`promote_if_absent`]).
    ///
    /// [`promote_if_absent`]: AuditDb::promote_if_absent
    async fn acquire(&self) -> Result<Connection, AuditError> {
        match &*self.db {
            Db::Memory(conn) => Ok(conn.clone()),
            Db::File(db) => {
                let conn = db.connect().seal()?;
                conn.busy_timeout(BUSY_TIMEOUT).seal()?;
                Ok(conn)
            }
        }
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        if count_text(
            &tx,
            "SELECT COUNT(*) FROM runs WHERE run_id = ?1",
            &start.run_id,
        )
        .await?
            > 0
        {
            return Err(AuditError::RunAlreadyExists {
                run_id: start.run_id.clone(),
            });
        }
        tx.execute(
            "INSERT INTO runs (
                run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
                started_ms, ended_ms, outcome, usage_json, transcript_xxh64
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, ?11)",
            params![
                start.run_id.clone(),
                opt_text(start.workflow_id.clone()),
                start.agent_id.clone(),
                start.run_kind.clone(),
                opt_text(start.step_key.clone()),
                start.harness.clone(),
                start.model.clone(),
                start.started_ms,
                RUNNING_OUTCOME,
                RUNNING_USAGE_JSON,
                RUNNING_TRANSCRIPT_XXH64,
            ],
        )
        .await
        .seal()?;
        tx.commit().await.seal()?;
        Ok(LifecycleRun {
            meta: running_meta(start),
            lifecycle: RunLifecycle::Running,
        })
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        let run = run_in_tx(&tx, run_id).await?;
        let Some(run) = run else {
            return Err(AuditError::RunNotFound {
                run_id: run_id.to_owned(),
            });
        };
        if classify_run(&run)? != RunLifecycle::Running {
            return Err(AuditError::RunNotRunning {
                run_id: run_id.to_owned(),
            });
        }

        let mut rows = tx
            .query(
                "SELECT MAX(seq) FROM tool_calls WHERE run_id = ?1",
                [run_id],
            )
            .await
            .seal()?;
        let row = rows
            .next()
            .await
            .seal()?
            .ok_or_else(|| AuditError::CorruptRow("MAX(seq) returned no row".into()))?;
        let max_seq = row.get::<Option<i64>>(0).seal()?;
        drop(rows);
        let seq = match max_seq {
            None => 0,
            Some(max) => max
                .checked_add(1)
                .ok_or_else(|| AuditError::SequenceExhausted {
                    run_id: run_id.to_owned(),
                })?,
        };
        let record = ToolCallRecord {
            seq,
            ts_ms: start.ts_ms,
            tool_name: start.tool_name.clone(),
            args_json: start.args_json.clone(),
            result_digest: PENDING_RESULT_DIGEST.to_owned(),
            result_bytes: PENDING_RESULT_BYTES,
            is_error: false,
        };
        tx.execute(
            "INSERT INTO tool_calls (
                run_id, seq, ts_ms, tool_name, args_json, result_digest, result_bytes, is_error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
            params![
                run_id,
                seq,
                start.ts_ms,
                start.tool_name.clone(),
                start.args_json.clone(),
                PENDING_RESULT_DIGEST,
                PENDING_RESULT_BYTES,
            ],
        )
        .await
        .seal()?;
        tx.commit().await.seal()?;
        Ok(LifecycleToolCall {
            record,
            lifecycle: ToolCallLifecycle::Pending,
        })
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        let run = run_in_tx(&tx, run_id).await?;
        let Some(run) = run else {
            return Err(AuditError::RunNotFound {
                run_id: run_id.to_owned(),
            });
        };
        if classify_run(&run)? != RunLifecycle::Running {
            return Err(AuditError::RunNotRunning {
                run_id: run_id.to_owned(),
            });
        }

        let changed = tx
            .execute(
                "UPDATE tool_calls
                 SET result_digest = ?3, result_bytes = ?4, is_error = ?5
                 WHERE run_id = ?1 AND seq = ?2
                   AND result_digest = '' AND result_bytes = -1 AND is_error = 0",
                params![
                    run_id,
                    seq,
                    finish.result_digest.clone(),
                    finish.result_bytes,
                    i64::from(finish.is_error),
                ],
            )
            .await
            .seal()?;
        if changed != 1 {
            if let Some(record) = tool_call_in_tx(&tx, run_id, seq).await? {
                match classify_tool_call(&record)? {
                    ToolCallLifecycle::Finished => {
                        return Err(AuditError::ToolCallNotPending {
                            run_id: run_id.to_owned(),
                            seq,
                        });
                    }
                    ToolCallLifecycle::Pending => {
                        return Err(AuditError::CorruptRow(format!(
                            "pending tool call ({run_id}, {seq}) compare-and-set changed zero rows"
                        )));
                    }
                }
            }
            return Err(AuditError::ToolCallNotFound {
                run_id: run_id.to_owned(),
                seq,
            });
        }
        let record = tool_call_in_tx(&tx, run_id, seq)
            .await?
            .ok_or_else(|| AuditError::CorruptRow("updated tool call disappeared".into()))?;
        tx.commit().await.seal()?;
        Ok(LifecycleToolCall {
            record,
            lifecycle: ToolCallLifecycle::Finished,
        })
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        let run = run_in_tx(&tx, run_id).await?;
        let Some(mut run) = run else {
            return Err(AuditError::RunNotFound {
                run_id: run_id.to_owned(),
            });
        };
        validate_run_finish(&run, finish)?;
        if classify_run(&run)? != RunLifecycle::Running {
            return Err(AuditError::RunNotRunning {
                run_id: run_id.to_owned(),
            });
        }
        let pending = pending_call_count_in_tx(&tx, run_id).await?;
        if pending > 0 {
            return Err(AuditError::PendingToolCalls {
                run_id: run_id.to_owned(),
                count: pending,
            });
        }
        let changed = tx
            .execute(
                "UPDATE runs
                 SET ended_ms = ?2, outcome = ?3, usage_json = ?4, transcript_xxh64 = ?5
                 WHERE run_id = ?1 AND ended_ms IS NULL
                   AND outcome = 'running' AND usage_json = '{}'
                   AND transcript_xxh64 = ''",
                params![
                    run_id,
                    finish.ended_ms,
                    finish.outcome.clone(),
                    finish.usage_json.clone(),
                    finish.transcript_xxh64.clone(),
                ],
            )
            .await
            .seal()?;
        if changed != 1 {
            return Err(AuditError::RunNotRunning {
                run_id: run_id.to_owned(),
            });
        }
        run.ended_ms = Some(finish.ended_ms);
        run.outcome.clone_from(&finish.outcome);
        run.usage_json.clone_from(&finish.usage_json);
        run.transcript_xxh64.clone_from(&finish.transcript_xxh64);
        tx.commit().await.seal()?;
        Ok(LifecycleRun {
            meta: run,
            lifecycle: RunLifecycle::Finished,
        })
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        let mut rows = tx
            .query(
                "SELECT run_id FROM runs WHERE agent_id = ?1 AND ended_ms IS NULL \
                 ORDER BY run_id",
                [agent_id],
            )
            .await
            .seal()?;
        let mut open = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            open.push(row.get::<String>(0).seal()?);
        }
        drop(rows);
        let mut closed = Vec::new();
        for run_id in open {
            let run = run_in_tx(&tx, &run_id)
                .await?
                .ok_or_else(|| AuditError::CorruptRow(format!("run {run_id} disappeared")))?;
            if classify_run(&run)? != RunLifecycle::Running {
                continue;
            }
            validate_run_finish(&run, finish)?;
            tx.execute(
                "UPDATE tool_calls SET result_bytes = 0
                 WHERE run_id = ?1 AND result_digest = '' AND result_bytes = -1 AND is_error = 0",
                [run_id.as_str()],
            )
            .await
            .seal()?;
            let changed = tx
                .execute(
                    "UPDATE runs
                     SET ended_ms = ?2, outcome = ?3, usage_json = ?4, transcript_xxh64 = ?5
                     WHERE run_id = ?1 AND ended_ms IS NULL AND outcome = 'running'",
                    params![
                        run_id.clone(),
                        finish.ended_ms,
                        finish.outcome.clone(),
                        finish.usage_json.clone(),
                        finish.transcript_xxh64.clone(),
                    ],
                )
                .await
                .seal()?;
            if changed != 1 {
                return Err(AuditError::CorruptRow(format!(
                    "running run {run_id} changed {changed} rows on close"
                )));
            }
            closed.push(run_id);
        }
        tx.commit().await.seal()?;
        Ok(closed)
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        let run = run_in_tx(&tx, run_id)
            .await?
            .ok_or_else(|| AuditError::RunNotFound {
                run_id: run_id.to_owned(),
            })?;
        let refused = |reason: &str| AuditError::InvalidRunCompletion {
            run_id: run_id.to_owned(),
            reason: reason.to_owned(),
        };
        if run.ended_ms.is_none() {
            return Err(refused("the run has not ended"));
        }
        if run.failure_detail.is_some() {
            return Err(refused("the run already carries a failure detail"));
        }
        let changed = tx
            .execute(
                "UPDATE runs SET failure_detail = ?2
                 WHERE run_id = ?1 AND ended_ms IS NOT NULL AND failure_detail IS NULL",
                params![run_id, detail],
            )
            .await
            .seal()?;
        if changed != 1 {
            return Err(AuditError::CorruptRow(format!(
                "run {run_id} changed {changed} rows recording its failure detail"
            )));
        }
        tx.commit().await.seal()?;
        Ok(())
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

        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        insert_run_atomic(&tx, run, tool_calls, contributions).await?;
        tx.commit().await.seal()?;
        Ok(PromoteReport {
            tool_calls_written: tool_calls.len(),
            contributions_written: contributions.len(),
        })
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
    /// once): the probe + insert run inside ONE `IMMEDIATE` transaction, and on the
    /// on-disk substrate ([`Db::File`]) each call holds its OWN sqlite session, so
    /// `BEGIN IMMEDIATE` takes the file write lock up front and concurrent callers
    /// serialize via that lock + [`BUSY_TIMEOUT`] (the loser waits, then observes
    /// the winner's row and no-ops) — never a racing double insert, never a
    /// "transaction within a transaction" error. A shared single connection could
    /// give neither guarantee, which is why [`Db::File`] connects per call.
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

        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;

        let already = count_text(
            &tx,
            "SELECT COUNT(*) FROM runs WHERE run_id = ?1",
            &run.run_id,
        )
        .await?;
        if already > 0 {
            let stored_run = run_in_tx(&tx, &run.run_id)
                .await?
                .ok_or_else(|| AuditError::CorruptRow("counted run disappeared".into()))?;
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
                &tx,
                "SELECT transcript_xxh64 FROM runs WHERE run_id = ?1",
                &run.run_id,
            )
            .await?;
            if stored_xxh64 != run.transcript_xxh64 {
                // Read-only tx: rollback (drop) releases the lock; nothing written.
                return Err(AuditError::PromoteDivergence {
                    run_id: run.run_id.clone(),
                    stored: stored_xxh64,
                    incoming: run.transcript_xxh64.clone(),
                });
            }
            // No-op: report the counts already durable for this run so the caller
            // sees a stable, non-zero row count on every retry (never a dup write).
            let tool_calls_written = count_text(
                &tx,
                "SELECT COUNT(*) FROM tool_calls WHERE run_id = ?1",
                &run.run_id,
            )
            .await? as usize;
            let contributions_written = count_text(
                &tx,
                "SELECT COUNT(*) FROM contributions WHERE run_id = ?1",
                &run.run_id,
            )
            .await? as usize;
            // Read-only tx: commit (nothing written) releases the lock cleanly.
            tx.commit().await.seal()?;
            return Ok(PromoteReport {
                tool_calls_written,
                contributions_written,
            });
        }

        insert_run_atomic(&tx, run, tool_calls, contributions).await?;
        tx.commit().await.seal()?;
        Ok(PromoteReport {
            tool_calls_written: tool_calls.len(),
            contributions_written: contributions.len(),
        })
    }

    /// Fetches one run by `run_id`; miss = `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn run(&self, run_id: &str) -> Result<Option<RunMeta>, AuditError> {
        let conn = self.acquire().await?;
        let mut rows = conn
            .query(&format!("{RUN_SELECT} WHERE run_id = ?1"), [run_id])
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(Some(run_from_row(&row)?)),
            None => Ok(None),
        }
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
        let sql = format!("{RUN_SELECT} WHERE workflow_id = ?1 ORDER BY started_ms DESC, run_id");
        let conn = self.acquire().await?;
        list_drained(&conn, &sql, vec![text(workflow_id)], limit, |r| {
            run_from_row(r)
        })
        .await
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
        let sql = format!("{RUN_SELECT} WHERE workflow_run_id = ?1 ORDER BY started_ms, run_id");
        let conn = self.acquire().await?;
        list_drained(&conn, &sql, vec![text(workflow_run_id)], limit, |r| {
            run_from_row(r)
        })
        .await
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
        let sql = format!("{RUN_SELECT} WHERE agent_id = ?1 ORDER BY started_ms DESC, run_id");
        let conn = self.acquire().await?;
        list_drained(&conn, &sql, vec![text(agent_id)], limit, |r| {
            run_from_row(r)
        })
        .await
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
        let conn = self.acquire().await?;
        list_drained(&conn, &sql, vec![text(run_id)], limit, |r| {
            tool_call_from_row(r)
        })
        .await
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
    /// NO SILENT CAP (SPEC INV-003). [`Retention::Forever`] prunes nothing but
    /// still writes a zero-count `gc_log` row (an auditable "kept all").
    ///
    /// Age anchor is `COALESCE(ended_ms, started_ms)`: a run with no recorded
    /// end ages from its start, so an in-flight-that-crashed run cannot linger
    /// forever.
    ///
    /// # Errors
    /// Driver failures (rolled back — the prune + journal are one transaction).
    pub async fn gc(&self, retention: Retention, now_ms: i64) -> Result<GcReport, AuditError> {
        let (label, cutoff) = match &retention {
            // Saturate an implausibly-huge window to i64::MAX rather than panic;
            // still bounded, still deterministic.
            Retention::Window(w) => {
                let window_ms = i64::try_from(w.as_millis()).unwrap_or(i64::MAX);
                (format!("window_ms:{window_ms}"), Some(now_ms - window_ms))
            }
            Retention::Forever => ("forever".to_owned(), None),
        };

        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;

        let report = match cutoff {
            None => GcReport {
                pruned_runs: 0,
                pruned_calls: 0,
                pruned_workflow_audits: 0,
            },
            Some(cutoff_ms) => {
                // Count children BEFORE deleting so the report is exact, then
                // delete children first (contributions are not journaled —
                // gc_log records runs, calls and reports), parent last.
                let pruned_calls = count(
                    &tx,
                    "SELECT COUNT(*) FROM tool_calls WHERE run_id IN \
                     (SELECT run_id FROM runs WHERE COALESCE(ended_ms, started_ms) < ?1)",
                    cutoff_ms,
                )
                .await?;
                let pruned_runs = count(
                    &tx,
                    "SELECT COUNT(*) FROM runs WHERE COALESCE(ended_ms, started_ms) < ?1",
                    cutoff_ms,
                )
                .await?;

                let expired = "run_id IN (SELECT run_id FROM runs WHERE \
                               COALESCE(ended_ms, started_ms) < ?1)";
                tx.execute(
                    &format!("DELETE FROM tool_calls WHERE {expired}"),
                    [cutoff_ms],
                )
                .await
                .seal()?;
                tx.execute(
                    &format!("DELETE FROM contributions WHERE {expired}"),
                    [cutoff_ms],
                )
                .await
                .seal()?;
                tx.execute(
                    "DELETE FROM runs WHERE COALESCE(ended_ms, started_ms) < ?1",
                    [cutoff_ms],
                )
                .await
                .seal()?;
                // A report ages from when it was written: the runs it was computed from are
                // older still, so they are already past the window with it.
                let pruned_workflow_audits = count(
                    &tx,
                    "SELECT COUNT(*) FROM workflow_audits WHERE created_ms < ?1",
                    cutoff_ms,
                )
                .await?;
                tx.execute(
                    "DELETE FROM workflow_audits WHERE created_ms < ?1",
                    [cutoff_ms],
                )
                .await
                .seal()?;

                GcReport {
                    pruned_runs,
                    pruned_calls,
                    pruned_workflow_audits,
                }
            }
        };

        tx.execute(
            "INSERT INTO gc_log \
             (ts_ms, retention, pruned_runs, pruned_calls, pruned_workflow_audits) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                now_ms,
                label,
                report.pruned_runs as i64,
                report.pruned_calls as i64,
                report.pruned_workflow_audits as i64,
            ],
        )
        .await
        .seal()?;
        tx.commit().await.seal()?;
        Ok(report)
    }

    /// Durably records ONE workflow's spawn lineage
    /// ([`AdmissionRecord`], `docs/MVP_DECISIONS_LOG.md` DL-171). Fail-CLOSED:
    /// the existence probe and the INSERT share one `IMMEDIATE` transaction, and
    /// the statement is a plain `INSERT` (never `OR REPLACE`), so a replayed
    /// admission can NEVER rewrite the lineage or `capability_hash` already on
    /// disk. This path itself decodes no persisted column, so no stored content
    /// can surface through its errors.
    ///
    /// This write path applies no ceiling to `depth`: it binds the caller's
    /// `i64` as data, and a RECURSION ceiling would belong to the per-definition
    /// declaration (HYLLA §1), which has no field to carry one.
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        if count_text(
            &tx,
            "SELECT COUNT(*) FROM workflow_admissions WHERE workflow_run_id = ?1",
            &admission.workflow_run_id,
        )
        .await?
            > 0
        {
            // Dropping `tx` unread rolls back; the stored row is never touched.
            return Err(AuditError::RunAlreadyExists {
                run_id: admission.workflow_run_id.clone(),
            });
        }
        tx.execute(
            "INSERT INTO workflow_admissions (
                workflow_run_id, root_workflow_run_id, parent_workflow_run_id,
                parent_agent_run_id, depth, definition_ancestry, capability_hash, created_ms,
                artifact_id, branch, snapshot
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                admission.workflow_run_id.clone(),
                admission.root_workflow_run_id.clone(),
                opt_text(admission.parent_workflow_run_id.clone()),
                opt_text(admission.parent_agent_run_id.clone()),
                admission.depth,
                admission.definition_ancestry.clone(),
                admission.capability_hash.clone(),
                admission.created_ms,
                admission.artifact_id.clone(),
                admission.branch.clone(),
                admission.snapshot,
            ],
        )
        .await
        .seal()?;
        tx.commit().await.seal()?;
        Ok(())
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
        let conn = self.acquire().await?;
        let mut rows = conn
            .query(
                &format!("{ADMISSION_SELECT} WHERE capability_hash = ?1 ORDER BY workflow_run_id"),
                [text(capability_hash)],
            )
            .await
            .seal()?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            found.push(admission_from_row(&row)?);
        }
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
        let conn = self.acquire().await?;
        let mut rows = conn
            .query(
                &format!("{ADMISSION_SELECT} WHERE workflow_run_id = ?1"),
                [text(workflow_run_id)],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(Some(admission_from_row(&row)?)),
            None => Ok(None),
        }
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
        let conn = self.acquire().await?;
        let mut rows = conn
            .query(
                &format!(
                    "{ADMISSION_SELECT} WHERE root_workflow_run_id = ?1 \
                     ORDER BY depth, workflow_run_id"
                ),
                [text(root_workflow_run_id)],
            )
            .await
            .seal()?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            found.push(admission_from_row(&row)?);
        }
        Ok(found)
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
        let conn = self.acquire().await?;
        let mut rows = conn
            .query(
                "SELECT * FROM workflow_admissions WHERE workflow_run_id = ?1",
                [text(workflow_run_id)],
            )
            .await
            .seal()?;
        let mut cells = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            for index in 0..row.column_count() {
                let column = row
                    .column_name(index)
                    .ok_or_else(|| {
                        AuditError::CorruptRow(format!("admission column {index} has no name"))
                    })?
                    .to_owned();
                cells.push((column, format!("{:?}", row.get_value(index).seal()?)));
            }
        }
        Ok(cells)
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
        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        if count_text(
            &tx,
            "SELECT COUNT(*) FROM workflow_audits WHERE workflow_run_id = ?1",
            &audit.workflow_run_id,
        )
        .await?
            > 0
        {
            // Dropping `tx` unread rolls back; the stored row is never touched.
            return Err(AuditError::WorkflowAuditExists {
                workflow_run_id: audit.workflow_run_id.clone(),
            });
        }
        tx.execute(
            "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_ms, report_json) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                audit.workflow_run_id.clone(),
                audit.workflow_id.clone(),
                audit.created_ms,
                audit.report_json.clone(),
            ],
        )
        .await
        .seal()?;
        tx.commit().await.seal()?;
        Ok(())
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
        let conn = self.acquire().await?;
        let mut rows = conn
            .query(
                "SELECT workflow_run_id, workflow_id, created_ms, report_json \
                 FROM workflow_audits WHERE workflow_run_id = ?1",
                [text(workflow_run_id)],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(Some(WorkflowAudit {
                workflow_run_id: row.get(0).seal()?,
                workflow_id: row.get(1).seal()?,
                created_ms: row.get(2).seal()?,
                report_json: row.get(3).seal()?,
            })),
            None => Ok(None),
        }
    }

    /// Borrows the shared in-memory connection (tests only). Memory-substrate
    /// only — the on-disk path has no single long-lived connection to borrow.
    #[cfg(test)]
    pub(crate) fn conn(&self) -> &Connection {
        match &*self.db {
            Db::Memory(conn) => conn,
            Db::File(_) => panic!("conn() test accessor is the memory substrate only"),
        }
    }
}

/// The `workflow_admissions` column list, in [`admission_from_row`] order.
const ADMISSION_SELECT: &str = "SELECT workflow_run_id, root_workflow_run_id, \
     parent_workflow_run_id, parent_agent_run_id, depth, definition_ancestry, capability_hash, \
     created_ms, artifact_id, branch, snapshot FROM workflow_admissions";

/// Decodes one [`ADMISSION_SELECT`] row.
fn admission_from_row(row: &libsql::Row) -> Result<AdmissionRecord, AuditError> {
    Ok(AdmissionRecord {
        workflow_run_id: row.get(0).seal()?,
        root_workflow_run_id: row.get(1).seal()?,
        parent_workflow_run_id: row.get::<Option<String>>(2).seal()?,
        parent_agent_run_id: row.get::<Option<String>>(3).seal()?,
        depth: row.get(4).seal()?,
        definition_ancestry: row.get(5).seal()?,
        capability_hash: row.get(6).seal()?,
        created_ms: row.get(7).seal()?,
        artifact_id: row.get(8).seal()?,
        branch: row.get(9).seal()?,
        snapshot: row.get(10).seal()?,
    })
}

/// The `runs` column list, in [`run_from_row`] order.
const RUN_SELECT: &str = "SELECT run_id, workflow_id, agent_id, run_kind, step_key, harness, \
     model, started_ms, ended_ms, outcome, usage_json, transcript_xxh64, \
     applied_deny_json, failure_detail, workflow_run_id, output_bytes FROM runs";

/// The `tool_calls` column list, in [`tool_call_from_row`] order.
const CALL_SELECT: &str = "SELECT seq, ts_ms, tool_name, args_json, result_digest, \
     result_bytes, is_error FROM tool_calls";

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
        return Err(AuditError::CorruptRow(format!(
            "run {} has mixed running/terminal columns",
            run.run_id
        )));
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
        return Err(AuditError::CorruptRow(format!(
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

/// Reads one run through an open transaction without releasing its write lock.
async fn run_in_tx(tx: &libsql::Transaction, run_id: &str) -> Result<Option<RunMeta>, AuditError> {
    let mut rows = tx
        .query(&format!("{RUN_SELECT} WHERE run_id = ?1"), [run_id])
        .await
        .seal()?;
    match rows.next().await.seal()? {
        Some(row) => Ok(Some(run_from_row(&row)?)),
        None => Ok(None),
    }
}

/// Reads one call through an open transaction for precise CAS failure mapping.
async fn tool_call_in_tx(
    tx: &libsql::Transaction,
    run_id: &str,
    seq: i64,
) -> Result<Option<ToolCallRecord>, AuditError> {
    let mut rows = tx
        .query(
            &format!("{CALL_SELECT} WHERE run_id = ?1 AND seq = ?2"),
            params![run_id, seq],
        )
        .await
        .seal()?;
    match rows.next().await.seal()? {
        Some(row) => Ok(Some(tool_call_from_row(&row)?)),
        None => Ok(None),
    }
}

/// Counts canonical pending calls while validating every child row. A malformed
/// mixed sentinel blocks run finalization as corruption, not as a false terminal.
async fn pending_call_count_in_tx(
    tx: &libsql::Transaction,
    run_id: &str,
) -> Result<u64, AuditError> {
    let mut rows = tx
        .query(
            &format!("{CALL_SELECT} WHERE run_id = ?1 ORDER BY seq"),
            [run_id],
        )
        .await
        .seal()?;
    let mut pending = 0_u64;
    while let Some(row) = rows.next().await.seal()? {
        let record = tool_call_from_row(&row)?;
        if classify_tool_call(&record)? == ToolCallLifecycle::Pending {
            pending = pending
                .checked_add(1)
                .ok_or_else(|| AuditError::CorruptRow("pending-call count overflow".into()))?;
        }
    }
    Ok(pending)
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
async fn insert_run_atomic(
    tx: &libsql::Transaction,
    run: &RunMeta,
    tool_calls: &[ToolCallRecord],
    contributions: &[Contribution],
) -> Result<(), AuditError> {
    tx.execute(
        "INSERT INTO runs (
            run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
            started_ms, ended_ms, outcome, usage_json, transcript_xxh64,
            applied_deny_json, failure_detail, workflow_run_id, output_bytes
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            run.run_id.clone(),
            opt_text(run.workflow_id.clone()),
            run.agent_id.clone(),
            run.run_kind.clone(),
            opt_text(run.step_key.clone()),
            run.harness.clone(),
            run.model.clone(),
            run.started_ms,
            opt_int(run.ended_ms),
            run.outcome.clone(),
            run.usage_json.clone(),
            run.transcript_xxh64.clone(),
            // Verbatim, and NULL only for a run that declared nothing: an empty
            // declaration must stay readable as a choice.
            opt_text(run.applied_deny_json.clone()),
            opt_text(run.failure_detail.clone()),
            opt_text(run.workflow_run_id.clone()),
            opt_int(run.output_bytes),
        ],
    )
    .await
    .seal()?;

    for call in tool_calls {
        tx.execute(
            "INSERT INTO tool_calls (
                run_id, seq, ts_ms, tool_name, args_json, result_digest, result_bytes, is_error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                run.run_id.clone(),
                call.seq,
                call.ts_ms,
                call.tool_name.clone(),
                call.args_json.clone(),
                call.result_digest.clone(),
                call.result_bytes,
                i64::from(call.is_error),
            ],
        )
        .await
        .seal()?;
    }

    for c in contributions {
        tx.execute(
            "INSERT INTO contributions (
                run_id, step_key, region_anchor_xxh64, agent_id, pct
             ) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                run.run_id.clone(),
                opt_text(c.step_key.clone()),
                c.region_anchor_xxh64.clone(),
                c.agent_id.clone(),
                c.pct,
            ],
        )
        .await
        .seal()?;
    }
    Ok(())
}

/// Runs a scalar `COUNT(*)` with a single `i64` `?1` parameter.
async fn count(tx: &libsql::Transaction, sql: &str, param: i64) -> Result<u64, AuditError> {
    let mut rows = tx.query(sql, [param]).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("COUNT(*) returned no row".into()))?;
    let n: i64 = row.get(0).seal()?;
    Ok(n.max(0) as u64)
}

/// Runs a scalar `COUNT(*)` with a single TEXT `?1` parameter (e.g. a `run_id`
/// existence / row-count probe).
async fn count_text(tx: &libsql::Transaction, sql: &str, param: &str) -> Result<u64, AuditError> {
    let mut rows = tx.query(sql, [param]).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("COUNT(*) returned no row".into()))?;
    let n: i64 = row.get(0).seal()?;
    Ok(n.max(0) as u64)
}

/// Reads one scalar TEXT column with a single TEXT `?1` parameter (e.g. the
/// stored `transcript_xxh64` for a divergence check). Errs [`AuditError::CorruptRow`]
/// if the query returns no row (the caller has already confirmed the row exists).
async fn scalar_text(
    tx: &libsql::Transaction,
    sql: &str,
    param: &str,
) -> Result<String, AuditError> {
    let mut rows = tx.query(sql, [param]).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("scalar TEXT query returned no row".into()))?;
    row.get(0).seal()
}

/// Cursor-drained list read honoring SPEC INV-003. `base_sql` MUST end after
/// its `ORDER BY`; this appends the `LIMIT` clause and fetches `limit + 1` as a
/// truncation probe (dropped from `items`). A limit-less read drains fully.
async fn list_drained<T, F>(
    conn: &Connection,
    base_sql: &str,
    params: Vec<Value>,
    limit: Option<usize>,
    mut row_to: F,
) -> Result<Listing<T>, AuditError>
where
    F: FnMut(&libsql::Row) -> Result<T, AuditError>,
{
    match limit {
        Some(n) => {
            let probe = n.saturating_add(1);
            let idx = params.len() + 1;
            let mut all = params;
            all.push(Value::Integer(probe as i64));
            let sql = format!("{base_sql} LIMIT ?{idx}");
            let mut rows = conn.query(&sql, all).await.seal()?;
            let mut items = Vec::with_capacity(n);
            let mut count = 0usize;
            while let Some(row) = rows.next().await.seal()? {
                count += 1;
                if count <= n {
                    items.push(row_to(&row)?);
                }
            }
            Ok(Listing {
                items,
                truncated: count > n,
            })
        }
        None => {
            let mut rows = conn.query(base_sql, params).await.seal()?;
            let mut items = Vec::new();
            while let Some(row) = rows.next().await.seal()? {
                items.push(row_to(&row)?);
            }
            Ok(Listing {
                items,
                truncated: false,
            })
        }
    }
}

/// Reconstructs a [`RunMeta`] from a `RUN_SELECT` row.
fn run_from_row(row: &libsql::Row) -> Result<RunMeta, AuditError> {
    Ok(RunMeta {
        run_id: row.get(0).seal()?,
        workflow_id: row.get::<Option<String>>(1).seal()?,
        agent_id: row.get(2).seal()?,
        run_kind: row.get(3).seal()?,
        step_key: row.get::<Option<String>>(4).seal()?,
        harness: row.get(5).seal()?,
        model: row.get(6).seal()?,
        started_ms: row.get(7).seal()?,
        ended_ms: row.get::<Option<i64>>(8).seal()?,
        outcome: row.get(9).seal()?,
        usage_json: row.get(10).seal()?,
        transcript_xxh64: row.get(11).seal()?,
        applied_deny_json: row.get::<Option<String>>(12).seal()?,
        failure_detail: row.get::<Option<String>>(13).seal()?,
        workflow_run_id: row.get::<Option<String>>(14).seal()?,
        output_bytes: row.get::<Option<i64>>(15).seal()?,
    })
}

/// Reconstructs a [`ToolCallRecord`] from a `CALL_SELECT` row.
fn tool_call_from_row(row: &libsql::Row) -> Result<ToolCallRecord, AuditError> {
    Ok(ToolCallRecord {
        seq: row.get(0).seal()?,
        ts_ms: row.get(1).seal()?,
        tool_name: row.get(2).seal()?,
        args_json: row.get(3).seal()?,
        result_digest: row.get(4).seal()?,
        result_bytes: row.get(5).seal()?,
        is_error: row.get::<i64>(6).seal()? != 0,
    })
}

/// A `String` as a bound text [`Value`].
fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

/// `Option<String>` → nullable text [`Value`] (NULL for `None`).
fn opt_text(s: Option<String>) -> Value {
    match s {
        Some(v) => Value::Text(v),
        None => Value::Null,
    }
}

/// `Option<i64>` → nullable integer [`Value`] (NULL for `None`).
fn opt_int(n: Option<i64>) -> Value {
    match n {
        Some(v) => Value::Integer(v),
        None => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open that meets another process's write lock WAITS for it, rather than failing
    /// `database is locked` — measured when concurrent agents each started a `hylla serve`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn open_waits_out_a_held_write_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        AuditDb::open(&path).await.expect("create");

        let holder = Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("second handle");
        let conn = holder.connect().expect("connect");
        conn.execute("BEGIN EXCLUSIVE", ())
            .await
            .expect("take the lock");
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            conn.execute("COMMIT", ()).await.expect("release the lock");
        });

        AuditDb::open(&path)
            .await
            .expect("an open behind a held lock waits for it");
        release.await.expect("the holder released");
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
            let db = AuditDb::open(&path).await.expect("first handle");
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

        let second = AuditDb::open(&path).await.expect("second handle");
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

        let third = AuditDb::open(&path).await.expect("third handle");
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
        let left = AuditDb::open(&path).await.expect("left handle");
        let right = AuditDb::open(&path).await.expect("right handle");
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
        let left = AuditDb::open(&path).await.expect("left handle");
        let right = AuditDb::open(&path).await.expect("right handle");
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

        let verify = AuditDb::open(&path).await.expect("verify handle");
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
        let finisher = AuditDb::open(&path).await.expect("finish handle");
        let starter = AuditDb::open(&path).await.expect("start handle");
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

        let verify = AuditDb::open(&path).await.expect("verify handle");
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
        assert!(matches!(err, AuditError::CorruptRow(_)));
        assert!(db.run("malformed").await.expect("query").is_none());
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
            assert!(matches!(strict, AuditError::CorruptRow(_)));
            assert!(db.run(id).await.expect("query strict").is_none());

            let idempotent = db
                .promote_if_absent(&malformed, &[call(0)], &[])
                .await
                .expect_err("idempotent promotion rejects malformed run");
            assert!(matches!(idempotent, AuditError::CorruptRow(_)));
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
        let mut rows = db
            .conn()
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name",
                (),
            )
            .await
            .expect("list");
        let mut tables = Vec::new();
        while let Some(r) = rows.next().await.expect("row") {
            tables.push(r.get::<String>(0).expect("name"));
        }
        assert_eq!(
            tables,
            vec![
                "contributions".to_owned(),
                "gc_log".to_owned(),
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
            .execute_batch("DROP TABLE runs; DROP TABLE tool_calls; DROP TABLE contributions; DROP TABLE gc_log; CREATE TABLE nodes (id TEXT);")
            .await
            .expect("reshape");
        let mut rows = corpus
            .conn()
            .query(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('runs','tool_calls','contributions','gc_log')",
                (),
            )
            .await
            .expect("count");
        let n: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(n, 0);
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

    /// Concurrency contract (W6a MUST-FIX): on the ON-DISK substrate, N tasks
    /// racing `promote_if_absent` for the SAME run_id over a shared `AuditDb` all
    /// succeed (one winner inserts, the rest observe its row and no-op) — never a
    /// "transaction within a transaction" error, never duplicate rows. This is the
    /// real production path (audit.db is a file); the per-call connection + file
    /// lock + busy_timeout serialize the writers.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_same_run_id_promotes_serialize_no_error_no_dup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path).await.expect("open file db");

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
    /// choice DL-304 (a) requires it to be.
    ///
    /// File-backed on purpose: the memory substrate shares ONE connection, so a
    /// value can survive there without ever crossing a durable boundary.
    #[tokio::test]
    async fn empty_deny_declaration_reads_back_distinct_from_no_declaration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path).await.expect("open file db");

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

        let read_empty = db.run("r-empty").await.expect("read").expect("empty row");
        let read_absent = db.run("r-absent").await.expect("read").expect("absent row");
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
        let db = AuditDb::open(&path).await.expect("open file db");

        let declared =
            r#"{ "ref":"packaging/lagom/deny/enricher.toml" ,  "tools":["Bash","Edit"] }"#;
        let mut promoted = run("r-declared", Some("wf1"), "a", 300);
        promoted.applied_deny_json = Some(declared.to_owned());
        db.promote(&promoted, &[], &[]).await.expect("promote");

        let read = db.run("r-declared").await.expect("read").expect("row");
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
        let mut rows = db
            .conn()
            .query(
                "SELECT retention, pruned_workflow_audits FROM gc_log ORDER BY gc_id",
                (),
            )
            .await
            .expect("gc_log");
        let mut journal = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            journal.push((
                row.get::<String>(0).expect("retention"),
                row.get::<i64>(1).expect("count"),
            ));
        }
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
        let mut rows = db
            .conn()
            .query(
                "SELECT retention, pruned_runs, pruned_calls FROM gc_log ORDER BY gc_id",
                (),
            )
            .await
            .expect("gc_log");
        let r = rows.next().await.unwrap().unwrap();
        assert_eq!(r.get::<String>(0).unwrap(), "window_ms:2000");
        assert_eq!(r.get::<i64>(1).unwrap(), 1);
        assert_eq!(r.get::<i64>(2).unwrap(), 2);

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
        let mut rows = db
            .conn()
            .query("SELECT COUNT(*) FROM gc_log", ())
            .await
            .expect("count gc_log");
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            2
        );
    }

    /// Migration is idempotent across re-opens and a future version is rejected.
    #[tokio::test]
    async fn migration_idempotent_and_future_version_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = AuditDb::open(&path).await.expect("open");
        db.promote(&run("r1", None, "a", 1), &[], &[])
            .await
            .expect("write");
        // Re-open: idempotent no-op, data preserved.
        let db2 = AuditDb::open(&path).await.expect("reopen");
        assert!(db2.run("r1").await.expect("q").is_some());

        // Future version => fail-loud.
        let mem = AuditDb::open_in_memory().await.expect("mem");
        mem.conn()
            .execute_batch("PRAGMA user_version = 999")
            .await
            .expect("bump");
        let err = crate::migrate::migrate(mem.conn())
            .await
            .expect_err("reject");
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
            let mut rows = db
                .conn()
                .query(&format!("SELECT COUNT(*) FROM {table}"), ())
                .await
                .expect("count");
            let n: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(n, 0, "{table} must be empty");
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

        let mut rows = db
            .conn()
            .query(
                "SELECT agent_id, pct FROM contributions ORDER BY agent_id",
                (),
            )
            .await
            .expect("q");
        let mut got = Vec::new();
        while let Some(r) = rows.next().await.expect("row") {
            got.push((r.get::<String>(0).unwrap(), r.get::<f64>(1).unwrap()));
        }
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
        let mut rows = db
            .conn()
            .query(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='contributions'",
                (),
            )
            .await
            .expect("q");
        let sql: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
        let norm = sql.to_lowercase();
        assert!(norm.contains("check"), "no CHECK in {sql}");
        assert!(
            norm.contains("pct >= 0") && norm.contains("pct <= 1"),
            "CHECK not the fraction bound: {sql}"
        );

        // The CHECK actually enforces at the storage layer.
        let e = db
            .conn()
            .execute(
                "INSERT INTO contributions (run_id, region_anchor_xxh64, agent_id, pct) \
                 VALUES ('x', 'h', 'a', 2.0)",
                (),
            )
            .await;
        assert!(e.is_err(), "DDL CHECK must reject out-of-range pct");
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
            let raw = Builder::new_local(path.as_std_path())
                .build()
                .await
                .expect("build v1");
            let conn = raw.connect().expect("conn");
            conn.execute_batch(crate::migrate::DDL_V1)
                .await
                .expect("ddl v1");
            conn.execute_batch("PRAGMA user_version = 1")
                .await
                .expect("stamp v1");
            conn.execute(
                "INSERT INTO contributions (run_id, step_key, region_anchor_xxh64, agent_id, pct) \
                 VALUES ('r1', 's1', 'cafe', 'a', 0.42)",
                (),
            )
            .await
            .expect("seed row");
        }

        // Open through AuditDb: migrates 1 -> SCHEMA_VERSION, i.e. THROUGH v2. The
        // subject stays the v2 `pct` CHECK; the stamp lands at the current version.
        let _db = AuditDb::open(&path).await.expect("open + migrate from v1");

        // Verify on a fresh raw connection to the same file.
        let raw = Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("reopen");
        let conn = raw.connect().expect("conn");
        let mut rows = conn.query("PRAGMA user_version", ()).await.expect("ver");
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            SCHEMA_VERSION,
            "migrated past v2 to the current SCHEMA_VERSION"
        );
        let mut rows = conn
            .query("SELECT pct FROM contributions WHERE run_id = 'r1'", ())
            .await
            .expect("q row");
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<f64>(0).unwrap(),
            0.42,
            "pre-existing in-range row preserved"
        );
        // CHECK now enforced on the migrated table.
        let e = conn
            .execute(
                "INSERT INTO contributions (run_id, region_anchor_xxh64, agent_id, pct) \
                 VALUES ('r2', 'h', 'a', 5.0)",
                (),
            )
            .await;
        assert!(e.is_err(), "post-migration CHECK must reject out-of-range");
    }

    /// Opens a FILE-BACKED audit.db (never `:memory:` — an in-memory suite proves
    /// nothing about a real on-disk row) and reads one admission back verbatim.
    async fn admission_row(db: &AuditDb, id: &str) -> Option<AdmissionRecord> {
        let conn = db.acquire().await.expect("conn");
        let mut rows = conn
            .query(
                "SELECT workflow_run_id, root_workflow_run_id, parent_workflow_run_id, \
                 parent_agent_run_id, depth, definition_ancestry, capability_hash, created_ms, \
                 artifact_id, branch, snapshot \
                 FROM workflow_admissions WHERE workflow_run_id = ?1",
                [id],
            )
            .await
            .expect("query");
        let row = rows.next().await.expect("rows")?;
        Some(AdmissionRecord {
            workflow_run_id: row.get(0).expect("pk"),
            root_workflow_run_id: row.get(1).expect("root"),
            parent_workflow_run_id: row.get(2).expect("parent wf"),
            parent_agent_run_id: row.get(3).expect("parent agent"),
            depth: row.get(4).expect("depth"),
            definition_ancestry: row.get(5).expect("ancestry"),
            capability_hash: row.get(6).expect("hash"),
            created_ms: row.get(7).expect("created"),
            artifact_id: row.get(8).expect("artifact"),
            branch: row.get(9).expect("branch"),
            snapshot: row.get(10).expect("snapshot"),
        })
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
        AuditDb::open(&path).await.expect("open file db")
    }

    /// One row lands and every field round-trips byte-equal, ancestry included
    /// (valid JSON, stored verbatim).
    #[tokio::test]
    async fn record_admission_persists_every_field_verbatim() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        let rec = admission("wf-1", 2);
        db.record_admission(&rec).await.expect("admit");
        assert_eq!(admission_row(&db, "wf-1").await.as_ref(), Some(&rec));
        // Ancestry round-trips as JSON the SQLite json1 layer itself can parse
        // (no serde_json dep here); two elements, in order.
        let conn = db.acquire().await.expect("conn");
        let mut rows = conn
            .query(
                "SELECT json_array_length(definition_ancestry), \
                 json_extract(definition_ancestry, '$[0]') FROM workflow_admissions",
                (),
            )
            .await
            .expect("json query");
        let row = rows.next().await.expect("rows").expect("row");
        assert_eq!(row.get::<i64>(0).expect("len"), 2);
        assert_eq!(row.get::<String>(1).expect("first"), "def-root");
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
        assert!(admission_row(&db, "wf-blank").await.is_none());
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
            assert!(admission_row(&db, padded).await.is_none());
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
            admission_row(&db, "wf-1").await.as_ref(),
            Some(&first),
            "stored lineage must be byte-identical to the first admission"
        );
    }

    /// `depth` is stored data: 4096 reaches disk and reads back unchanged, so
    /// neither this write path nor the `INTEGER` column caps below it (HYLLA §1).
    #[tokio::test]
    async fn deep_admission_is_accepted_no_compiled_in_ceiling() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = file_db(&dir).await;
        db.record_admission(&admission("wf-deep", 4096))
            .await
            .expect("deep lineage accepted");
        assert_eq!(
            admission_row(&db, "wf-deep").await.expect("row").depth,
            4096
        );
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

    /// The default retention is a 30-day window ([`DEFAULT_RETENTION_DAYS`]).
    #[test]
    fn default_retention_is_thirty_days() {
        use std::time::Duration;
        assert_eq!(
            Retention::default(),
            Retention::Window(Duration::from_secs(30 * 24 * 60 * 60))
        );
    }

    /// A promoted agent run names the WORKFLOW run that spawned it and the bytes
    /// it produced; the lookup by workflow run returns exactly that run's agents,
    /// never another run's, never a standalone one.
    #[tokio::test]
    async fn runs_are_found_by_the_workflow_run_that_spawned_them() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
        let db = AuditDb::open(&path).await.expect("open");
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

        let reopened = AuditDb::open(&path).await.expect("reopen");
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
        AuditDb::open(&path)
            .await
            .expect("open")
            .record_workflow_audit(&workflow_audit("wf-run-1", report))
            .await
            .expect("record");

        let reopened = AuditDb::open(&path).await.expect("reopen");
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
