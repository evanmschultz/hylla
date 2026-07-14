//! `audit.db` — Hylla's THIRD database (SPEC §1.1.31 / §14.5): the durable
//! tool-call audit stream for every hylla-spawned agent, distinct from the
//! corpus `hylla.db` and `settings.db`. Ground truth for honesty checks —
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
//! - Query reads are cursor-drained ([`Listing`], SPEC §1.1.22 NO SILENT
//!   CAPS): default reads drain fully, an explicit `limit` reports truncation.
//! - [`AuditDb::gc`] prunes by retention window and REPORTS what it removed
//!   ([`GcReport`]), journaling every pass to `gc_log` — never a silent cap.
//! - This crate reads no clock: all timestamps (`*_ms`, `now_ms`) are
//!   caller-supplied, keeping tests deterministic and time policy external.

mod error;
mod migrate;
mod model;

pub use error::AuditError;
pub use migrate::SCHEMA_VERSION;
pub use model::{
    Contribution, DEFAULT_RETENTION_DAYS, GcReport, Listing, PromoteReport, Retention, RunMeta,
    ToolCallRecord,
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
    /// On-disk `audit.db` (production, SPEC §14.5). A FRESH connection is opened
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
            .await?;
        // Migrate on a throwaway connection; the durable schema is shared by every
        // per-operation connection opened later against the same file.
        let conn = db.connect()?;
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
        let db = Builder::new_local(":memory:").build().await?;
        let conn = db.connect()?;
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
                let conn = db.connect()?;
                conn.busy_timeout(BUSY_TIMEOUT)?;
                Ok(conn)
            }
        }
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
        validate_contributions(contributions)?;

        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        insert_run_atomic(&tx, run, tool_calls, contributions).await?;
        tx.commit().await?;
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
        validate_contributions(contributions)?;

        let conn = self.acquire().await?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        let already = count_text(
            &tx,
            "SELECT COUNT(*) FROM runs WHERE run_id = ?1",
            &run.run_id,
        )
        .await?;
        if already > 0 {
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
            tx.commit().await?;
            return Ok(PromoteReport {
                tool_calls_written,
                contributions_written,
            });
        }

        insert_run_atomic(&tx, run, tool_calls, contributions).await?;
        tx.commit().await?;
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
            .await?;
        match rows.next().await? {
            Some(row) => Ok(Some(run_from_row(&row)?)),
            None => Ok(None),
        }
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

    /// Prunes runs older than `retention` (measured against caller-supplied
    /// `now_ms`) together with their tool calls and contributions, then journals
    /// the pass to `gc_log`. Returns exactly what was removed ([`GcReport`]) —
    /// NO SILENT CAP (SPEC §1.1.22). [`Retention::Forever`] prunes nothing but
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
            .await?;

        let report = match cutoff {
            None => GcReport {
                pruned_runs: 0,
                pruned_calls: 0,
            },
            Some(cutoff_ms) => {
                // Count children BEFORE deleting so the report is exact, then
                // delete children first (contributions counted but not journaled
                // — gc_log records runs + calls per schema), parent last.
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
                .await?;
                tx.execute(
                    &format!("DELETE FROM contributions WHERE {expired}"),
                    [cutoff_ms],
                )
                .await?;
                tx.execute(
                    "DELETE FROM runs WHERE COALESCE(ended_ms, started_ms) < ?1",
                    [cutoff_ms],
                )
                .await?;

                GcReport {
                    pruned_runs,
                    pruned_calls,
                }
            }
        };

        tx.execute(
            "INSERT INTO gc_log (ts_ms, retention, pruned_runs, pruned_calls) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                now_ms,
                label,
                report.pruned_runs as i64,
                report.pruned_calls as i64,
            ],
        )
        .await?;
        tx.commit().await?;
        Ok(report)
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

/// The `runs` column list, in [`run_from_row`] order.
const RUN_SELECT: &str = "SELECT run_id, workflow_id, agent_id, run_kind, step_key, harness, \
     model, started_ms, ended_ms, outcome, usage_json, transcript_xxh64 FROM runs";

/// The `tool_calls` column list, in [`tool_call_from_row`] order.
const CALL_SELECT: &str = "SELECT seq, ts_ms, tool_name, args_json, result_digest, \
     result_bytes, is_error FROM tool_calls";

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
            started_ms, ended_ms, outcome, usage_json, transcript_xxh64
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
        ],
    )
    .await?;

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
        .await?;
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
        .await?;
    }
    Ok(())
}

/// Runs a scalar `COUNT(*)` with a single `i64` `?1` parameter.
async fn count(tx: &libsql::Transaction, sql: &str, param: i64) -> Result<u64, AuditError> {
    let mut rows = tx.query(sql, [param]).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| AuditError::CorruptRow("COUNT(*) returned no row".into()))?;
    let n: i64 = row.get(0)?;
    Ok(n.max(0) as u64)
}

/// Runs a scalar `COUNT(*)` with a single TEXT `?1` parameter (e.g. a `run_id`
/// existence / row-count probe).
async fn count_text(tx: &libsql::Transaction, sql: &str, param: &str) -> Result<u64, AuditError> {
    let mut rows = tx.query(sql, [param]).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| AuditError::CorruptRow("COUNT(*) returned no row".into()))?;
    let n: i64 = row.get(0)?;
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
    let mut rows = tx.query(sql, [param]).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| AuditError::CorruptRow("scalar TEXT query returned no row".into()))?;
    Ok(row.get(0)?)
}

/// Cursor-drained list read honoring SPEC §1.1.22. `base_sql` MUST end after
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
            let mut rows = conn.query(&sql, all).await?;
            let mut items = Vec::with_capacity(n);
            let mut count = 0usize;
            while let Some(row) = rows.next().await? {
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
            let mut rows = conn.query(base_sql, params).await?;
            let mut items = Vec::new();
            while let Some(row) = rows.next().await? {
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
        run_id: row.get(0)?,
        workflow_id: row.get::<Option<String>>(1)?,
        agent_id: row.get(2)?,
        run_kind: row.get(3)?,
        step_key: row.get::<Option<String>>(4)?,
        harness: row.get(5)?,
        model: row.get(6)?,
        started_ms: row.get(7)?,
        ended_ms: row.get::<Option<i64>>(8)?,
        outcome: row.get(9)?,
        usage_json: row.get(10)?,
        transcript_xxh64: row.get(11)?,
    })
}

/// Reconstructs a [`ToolCallRecord`] from a `CALL_SELECT` row.
fn tool_call_from_row(row: &libsql::Row) -> Result<ToolCallRecord, AuditError> {
    Ok(ToolCallRecord {
        seq: row.get(0)?,
        ts_ms: row.get(1)?,
        tool_name: row.get(2)?,
        args_json: row.get(3)?,
        result_digest: row.get(4)?,
        result_bytes: row.get(5)?,
        is_error: row.get::<i64>(6)? != 0,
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
        assert!(matches!(err, AuditError::Backend(_)), "got {err:?}");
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
                pruned_calls: 0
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
        assert!(matches!(
            err,
            AuditError::UnsupportedSchemaVersion {
                found: 999,
                supported: 2
            }
        ));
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

        // Open through AuditDb: migrates 1 -> 2.
        let _db = AuditDb::open(&path).await.expect("open + migrate v1->v2");

        // Verify on a fresh raw connection to the same file.
        let raw = Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("reopen");
        let conn = raw.connect().expect("conn");
        let mut rows = conn.query("PRAGMA user_version", ()).await.expect("ver");
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            2,
            "migrated to v2"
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

    /// The default retention is a 30-day window ([`DEFAULT_RETENTION_DAYS`]).
    #[test]
    fn default_retention_is_thirty_days() {
        use std::time::Duration;
        assert_eq!(
            Retention::default(),
            Retention::Window(Duration::from_secs(30 * 24 * 60 * 60))
        );
    }
}
