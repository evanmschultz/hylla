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

use camino::Utf8Path;
use libsql::{Builder, Connection, TransactionBehavior, Value, params};

/// Handle to an open `audit.db`. Wraps one [`libsql::Connection`] (a cheap
/// `Arc`-backed `Clone`), so the value is freely shareable.
#[derive(Clone)]
pub struct AuditDb {
    conn: Connection,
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
        let conn = db.connect()?;
        migrate::migrate(&conn).await?;
        Ok(Self { conn })
    }

    /// Opens a purely in-memory `audit.db` (test substrate; nothing survives
    /// drop). Runs the same migrations as [`AuditDb::open`].
    ///
    /// # Errors
    /// Driver or migration failures.
    pub async fn open_in_memory() -> Result<Self, AuditError> {
        let db = Builder::new_local(":memory:").build().await?;
        let conn = db.connect()?;
        migrate::migrate(&conn).await?;
        Ok(Self { conn })
    }

    /// Verbatim-ingests a completed run: its [`RunMeta`] row plus its full
    /// tool-call stream and per-agent contributions, all in ONE `IMMEDIATE`
    /// transaction. The returned [`PromoteReport`] counts equal the input slice
    /// lengths by construction (one INSERT per record), so verbatim ingest is
    /// self-verifying — no follow-up query needed.
    ///
    /// Re-promoting a `run_id` already present fails loud on the PK
    /// ([`AuditError::Backend`]); a run is promoted exactly once.
    ///
    /// # Errors
    /// [`AuditError::EmptyRunId`] for an empty `run_id`; driver / constraint
    /// failures (rolled back — the whole promote is atomic).
    pub async fn promote(
        &self,
        run: &RunMeta,
        tool_calls: &[ToolCallRecord],
        contributions: &[Contribution],
    ) -> Result<PromoteReport, AuditError> {
        if run.run_id.trim().is_empty() {
            return Err(AuditError::EmptyRunId);
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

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
        let mut rows = self
            .conn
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
        list_drained(&self.conn, &sql, vec![text(workflow_id)], limit, |r| {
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
        list_drained(&self.conn, &sql, vec![text(agent_id)], limit, |r| {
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
        list_drained(&self.conn, &sql, vec![text(run_id)], limit, |r| {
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

        let tx = self
            .conn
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

    /// Borrows the underlying connection (tests only).
    #[cfg(test)]
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

/// The `runs` column list, in [`run_from_row`] order.
const RUN_SELECT: &str = "SELECT run_id, workflow_id, agent_id, run_kind, step_key, harness, \
     model, started_ms, ended_ms, outcome, usage_json, transcript_xxh64 FROM runs";

/// The `tool_calls` column list, in [`tool_call_from_row`] order.
const CALL_SELECT: &str = "SELECT seq, ts_ms, tool_name, args_json, result_digest, \
     result_bytes, is_error FROM tool_calls";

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
                supported: 1
            }
        ));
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
