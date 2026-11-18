//! Retention of model calls, on a real file with a fixture clock: bodies go
//! after the compact window, whole calls after the delete window, each pass is
//! journaled with its exact counts, and nothing else in audit.db is touched.

use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_audit::{
    AdmissionRecord, AuditDb, AuditError, Contribution, GcReport, ModelCallBodies,
    ModelCallBodiesRead, ModelCallEnd, ModelCallGcReport, ModelCallOutcome, ModelCallRecord,
    ModelCallRetention, ModelCallStart, ModelCallWrite, Retention, RunMeta, ToolCallRecord,
    WorkflowAudit,
};
use rusqlite::types::Value;

const DAY: i64 = 86_400_000;
/// The fixture clock: every pass runs at this time unless a test says otherwise.
const NOW: i64 = 100 * DAY;
const COMPACT: i64 = 7 * DAY;
const DELETE: i64 = 30 * DAY;

const REQUEST: &str =
    "{\"model\":\"m\",\"messages\":[{\"role\":\"user\",\"content\":\"h\\u00e9 ✓\"}]}";
const RESPONSE: &str = "{\"choices\":[{\"message\":{\"content\":\"svar ✓\"}}]}";

/// Every table retention must leave alone, in the order they are compared.
const OTHER_TABLES: [&str; 5] = [
    "runs",
    "tool_calls",
    "contributions",
    "workflow_audits",
    "workflow_admissions",
];

fn ms(n: i64) -> Duration {
    Duration::from_millis(u64::try_from(n).expect("a non-negative window"))
}

/// The shipped shape: 7 days to compaction, 30 to deletion.
fn retention() -> ModelCallRetention {
    ModelCallRetention {
        compact_after: ms(COMPACT),
        delete_after: Some(ms(DELETE)),
    }
}

fn path_in(dir: &tempfile::TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path")
}

async fn open(dir: &tempfile::TempDir) -> AuditDb {
    AuditDb::open(path_in(dir), hylla_test_support::shipped_lock_policy())
        .await
        .expect("open")
}

/// A second connection on the file, so what is read is what is on disk.
fn raw(dir: &tempfile::TempDir) -> rusqlite::Connection {
    rusqlite::Connection::open(dir.path().join("audit.db")).expect("raw connection")
}

fn scalar(dir: &tempfile::TempDir, sql: &str) -> i64 {
    raw(dir)
        .query_row(sql, (), |row| row.get(0))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// Every column of every row `sql` selects, as stored.
fn rows(dir: &tempfile::TempDir, sql: &str) -> Vec<Vec<Value>> {
    let conn = raw(dir);
    let mut statement = conn.prepare(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
    let width = statement.column_count();
    statement
        .query_map((), |row| {
            (0..width)
                .map(|i| row.get::<_, Value>(i))
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .collect::<Result<_, _>>()
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// Every row of every table retention must leave alone.
fn other_tables(dir: &tempfile::TempDir) -> Vec<Vec<Vec<Value>>> {
    OTHER_TABLES
        .iter()
        .map(|table| rows(dir, &format!("SELECT * FROM {table} ORDER BY rowid")))
        .collect()
}

/// One call's metadata row and body row, whole, as stored.
fn call_rows(dir: &tempfile::TempDir, call_id: &str) -> (Vec<Vec<Value>>, Vec<Vec<Value>>) {
    (
        rows(
            dir,
            &format!("SELECT * FROM model_calls WHERE call_id = '{call_id}'"),
        ),
        rows(
            dir,
            &format!("SELECT * FROM model_call_bodies WHERE call_id = '{call_id}'"),
        ),
    )
}

/// Every `gc_log` pass: retention label, then the five counters.
fn journal(dir: &tempfile::TempDir) -> Vec<(String, i64, i64, i64, i64, i64)> {
    let conn = raw(dir);
    let mut statement = conn
        .prepare(
            "SELECT retention, pruned_runs, pruned_calls, pruned_workflow_audits, \
             compacted_model_calls, pruned_model_calls FROM gc_log ORDER BY gc_id",
        )
        .expect("prepare");
    statement
        .query_map((), |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// The model-call counters of every `gc_log` pass.
fn model_call_journal(dir: &tempfile::TempDir) -> Vec<(i64, i64)> {
    journal(dir)
        .into_iter()
        .map(|(_, _, _, _, compacted, pruned)| (compacted, pruned))
        .collect()
}

fn start(call_id: &str, run_id: &str, started_ms: i64) -> ModelCallStart {
    ModelCallStart {
        call_id: call_id.to_owned(),
        label: "api".to_owned(),
        run_id: Some(run_id.to_owned()),
        workflow_run_id: Some("wf-run-1".to_owned()),
        step_key: Some("summarize".to_owned()),
        item_id: Some("node-7".to_owned()),
        attempt: Some(1),
        round: Some(1),
        provider: "local".to_owned(),
        model: "m".to_owned(),
        endpoint: "chat/completions".to_owned(),
        started_ms,
        request_body: REQUEST.to_owned(),
        request_xxh64: "00aa".to_owned(),
    }
}

fn end(ended_ms: i64) -> ModelCallEnd {
    ModelCallEnd {
        ended_ms,
        elapsed_ms: 40,
        outcome: ModelCallOutcome::Ok,
        http_status: Some(200),
        error_detail: None,
        prompt_tokens: Some(5),
        completion_tokens: Some(2),
        total_tokens: Some(7),
        reasoning_tokens: Some(1),
        cost: Some(0.25),
        usage_json: Some(r#"{"total_tokens":7}"#.to_owned()),
        response_body: Some(RESPONSE.to_owned()),
        response_xxh64: Some("00bb".to_owned()),
    }
}

/// Begins and finishes one call of `run_id` started at `started_ms`.
async fn finished_call(db: &AuditDb, call_id: &str, run_id: &str, started_ms: i64) {
    db.begin_model_call(&start(call_id, run_id, started_ms))
        .await
        .expect("begin");
    db.finish_model_call(call_id, &end(started_ms + 40))
        .await
        .expect("finish");
}

async fn record(db: &AuditDb, call_id: &str, run_id: &str) -> ModelCallRecord {
    db.model_calls_by_run(run_id, None)
        .await
        .expect("list")
        .items
        .into_iter()
        .find(|call| call.call_id == call_id)
        .unwrap_or_else(|| panic!("{call_id} is listed"))
}

async fn bodies(db: &AuditDb, call_id: &str) -> ModelCallBodiesRead {
    db.model_call_bodies(call_id).await.expect("bodies")
}

fn stored(call_id: &str) -> ModelCallBodiesRead {
    ModelCallBodiesRead::Stored(ModelCallBodies {
        call_id: call_id.to_owned(),
        request_body: REQUEST.to_owned(),
        response_body: Some(RESPONSE.to_owned()),
    })
}

fn report(compacted: u64, pruned: u64) -> ModelCallGcReport {
    ModelCallGcReport {
        compacted_model_calls: compacted,
        pruned_model_calls: pruned,
    }
}

fn agent_run(run_id: &str, started_ms: i64) -> RunMeta {
    RunMeta {
        run_id: run_id.to_owned(),
        workflow_id: Some("wf".to_owned()),
        agent_id: "agent".to_owned(),
        run_kind: "enrichment".to_owned(),
        step_key: Some("s1".to_owned()),
        harness: "claude".to_owned(),
        model: "opus".to_owned(),
        started_ms,
        ended_ms: Some(started_ms + 1_000),
        outcome: "ok".to_owned(),
        usage_json: r#"{"in":10}"#.to_owned(),
        transcript_xxh64: "deadbeef".to_owned(),
        applied_deny_json: None,
        failure_detail: None,
        workflow_run_id: Some("wf-run-1".to_owned()),
        output_bytes: Some(3),
    }
}

fn tool_call(seq: i64) -> ToolCallRecord {
    ToolCallRecord {
        seq,
        ts_ms: 1_000 + seq,
        tool_name: "hylla_x".to_owned(),
        args_json: "{}".to_owned(),
        result_digest: "abc".to_owned(),
        result_bytes: 42,
        is_error: false,
    }
}

/// One old row in every table retention must leave alone, each far older
/// than both windows.
async fn seed_other_tables(db: &AuditDb) {
    db.promote(
        &agent_run("r-old", 1_000),
        &[tool_call(0), tool_call(1)],
        &[Contribution {
            step_key: Some("s1".to_owned()),
            region_anchor_xxh64: "ff".to_owned(),
            agent_id: "agent".to_owned(),
            pct: 0.5,
        }],
    )
    .await
    .expect("promote");
    db.record_workflow_audit(&WorkflowAudit {
        workflow_run_id: "wf-run-1".to_owned(),
        workflow_id: "wf".to_owned(),
        created_ms: 2_000,
        report_json: "{}".to_owned(),
    })
    .await
    .expect("workflow audit");
    db.record_admission(&AdmissionRecord {
        workflow_run_id: "wf-run-1".to_owned(),
        root_workflow_run_id: "wf-run-1".to_owned(),
        parent_workflow_run_id: None,
        parent_agent_run_id: None,
        depth: 0,
        definition_ancestry: r#"["wf"]"#.to_owned(),
        capability_hash: "cap-hash".to_owned(),
        created_ms: 3_000,
        artifact_id: "artifact".to_owned(),
        branch: "main".to_owned(),
        snapshot: 1,
    })
    .await
    .expect("admission");
}

/// A call started exactly one compact window ago keeps its bodies; one
/// started a millisecond earlier loses them; one a millisecond later keeps
/// them.
#[tokio::test]
async fn compaction_keeps_a_call_at_the_cutoff_and_takes_one_a_millisecond_older() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "older", "r1", NOW - COMPACT - 1).await;
    finished_call(&db, "at", "r1", NOW - COMPACT).await;
    finished_call(&db, "newer", "r1", NOW - COMPACT + 1).await;

    let got = db.gc_model_calls(retention(), NOW).await.expect("gc");

    assert_eq!(got, report(1, 0));
    assert_eq!(
        bodies(&db, "older").await,
        ModelCallBodiesRead::Compacted { compacted_ms: NOW }
    );
    assert_eq!(bodies(&db, "at").await, stored("at"));
    assert_eq!(bodies(&db, "newer").await, stored("newer"));
    assert_eq!(record(&db, "at", "r1").await.compacted_ms, None);
    assert_eq!(scalar(&dir, "SELECT count(*) FROM model_calls"), 3);
}

/// A call started exactly one delete window ago stays (compacted); one
/// started a millisecond earlier goes whole, bodies and all.
#[tokio::test]
async fn deletion_keeps_a_call_at_the_cutoff_and_takes_one_a_millisecond_older() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "older", "r1", NOW - DELETE - 1).await;
    finished_call(&db, "at", "r1", NOW - DELETE).await;
    finished_call(&db, "newer", "r1", NOW - DELETE + 1).await;

    let got = db.gc_model_calls(retention(), NOW).await.expect("gc");

    assert_eq!(got, report(2, 1));
    assert_eq!(bodies(&db, "older").await, ModelCallBodiesRead::NotFound);
    assert_eq!(
        call_rows(&dir, "older"),
        (Vec::new(), Vec::new()),
        "the deleted call leaves no metadata row and no body row"
    );
    for kept in ["at", "newer"] {
        assert_eq!(record(&db, kept, "r1").await.compacted_ms, Some(NOW));
        assert_eq!(
            bodies(&db, kept).await,
            ModelCallBodiesRead::Compacted { compacted_ms: NOW }
        );
    }
}

/// Compaction keeps every metadata value and marks the row; the bodies read
/// as removed by retention, not as empty and not as missing by fault.
#[tokio::test]
async fn a_compacted_call_keeps_its_metadata_and_reads_as_compacted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "c1", "r1", NOW - COMPACT - 1).await;
    let before = record(&db, "c1", "r1").await;
    assert_eq!(before.compacted_ms, None);

    db.gc_model_calls(retention(), NOW).await.expect("gc");

    let after = record(&db, "c1", "r1").await;
    assert_eq!(
        after,
        ModelCallRecord {
            compacted_ms: Some(NOW),
            ..before.clone()
        }
    );
    assert_eq!(
        (
            after.prompt_tokens,
            after.completion_tokens,
            after.total_tokens
        ),
        (Some(5), Some(2), Some(7))
    );
    assert_eq!(after.reasoning_tokens, Some(1));
    assert_eq!(after.cost, Some(0.25));
    assert_eq!(
        (after.request_bytes, after.response_bytes),
        (REQUEST.len() as i64, Some(RESPONSE.len() as i64))
    );
    assert_eq!(
        (
            after.request_xxh64.as_str(),
            after.response_xxh64.as_deref()
        ),
        ("00aa", Some("00bb"))
    );
    assert_eq!(
        bodies(&db, "c1").await,
        ModelCallBodiesRead::Compacted { compacted_ms: NOW }
    );
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_call_bodies WHERE call_id = 'c1'"
        ),
        0
    );
}

/// A call missing its body row by fault is not hidden as compacted: retention
/// leaves it unmarked, its bodies read as corrupt, and a late finish on it is
/// refused as corrupt with nothing written.
#[tokio::test]
async fn a_call_missing_its_bodies_by_fault_stays_a_fault() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    db.begin_model_call(&start("lost", "r1", NOW - COMPACT - 1))
        .await
        .expect("begin");
    raw(&dir)
        .execute("DELETE FROM model_call_bodies WHERE call_id = 'lost'", ())
        .expect("remove the body row by hand");

    let got = db.gc_model_calls(retention(), NOW).await.expect("gc");

    assert_eq!(got, report(0, 0));
    assert_eq!(record(&db, "lost", "r1").await.compacted_ms, None);
    let err = db.model_call_bodies("lost").await.expect_err("a fault");
    assert!(matches!(err, AuditError::CorruptRow { .. }), "{err:?}");
    let err = db
        .finish_model_call("lost", &end(NOW))
        .await
        .expect_err("a finish with nowhere to put its response");
    assert!(matches!(err, AuditError::CorruptRow { .. }), "{err:?}");
    assert_eq!(
        record(&db, "lost", "r1").await.outcome,
        ModelCallOutcome::Pending
    );
}

/// A pass that finds its counts disagree fails whole: the deletion it already
/// made in the same transaction is rolled back and no `gc_log` row is written.
#[tokio::test]
async fn a_pass_whose_counts_disagree_rolls_back_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "compacted", "r1", NOW - COMPACT - 1).await;
    finished_call(&db, "deletable", "r1", NOW - DELETE - 1).await;
    let never_delete = ModelCallRetention {
        compact_after: ms(COMPACT),
        delete_after: None,
    };
    let first = db.gc_model_calls(never_delete, NOW).await.expect("gc");
    assert_eq!(first, report(2, 0));
    raw(&dir)
        .execute(
            "INSERT INTO model_call_bodies (call_id, request_body, response_body) \
             VALUES ('compacted', 'req', 'resp')",
            (),
        )
        .expect("give a compacted call a body row by hand");
    let journal_before = journal(&dir);
    let deletable_before = call_rows(&dir, "deletable");
    let compacted_before = call_rows(&dir, "compacted");
    assert_eq!(deletable_before.0.len(), 1);
    assert_eq!(compacted_before.1.len(), 1);

    let err = db
        .gc_model_calls(retention(), NOW)
        .await
        .expect_err("counts disagree");

    assert!(matches!(err, AuditError::CorruptRow { .. }), "{err:?}");
    assert_eq!(call_rows(&dir, "deletable"), deletable_before);
    assert_eq!(call_rows(&dir, "compacted"), compacted_before);
    assert_eq!(journal(&dir), journal_before);
    assert_eq!(journal_before.len(), 1);
}

/// Calls inside both windows and calls of other runs are byte-identical after
/// a pass, and every other table keeps every row and every value.
#[tokio::test]
async fn newer_calls_other_runs_and_other_tables_are_untouched() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    seed_other_tables(&db).await;
    finished_call(&db, "old-a", "run-a", NOW - DELETE - 1).await;
    finished_call(&db, "mid-a", "run-a", NOW - COMPACT - 1).await;
    finished_call(&db, "new-a", "run-a", NOW - 1).await;
    finished_call(&db, "new-b", "run-b", NOW - COMPACT).await;
    db.begin_model_call(&start("pending-b", "run-b", NOW - 10))
        .await
        .expect("begin");
    let kept = ["new-a", "new-b", "pending-b"];
    let calls_before: Vec<_> = kept.iter().map(|id| call_rows(&dir, id)).collect();
    let others_before = other_tables(&dir);
    assert!(
        others_before.iter().all(|table| !table.is_empty()),
        "every other table holds a row for the check to range over"
    );

    let got = db.gc_model_calls(retention(), NOW).await.expect("gc");

    assert_eq!(got, report(1, 1));
    let calls_after: Vec<_> = kept.iter().map(|id| call_rows(&dir, id)).collect();
    assert_eq!(calls_after, calls_before);
    for (metadata, body) in &calls_after {
        assert_eq!((metadata.len(), body.len()), (1, 1));
    }
    assert_eq!(other_tables(&dir), others_before);
}

/// With no delete window nothing is ever deleted, however old: calls from
/// 1970 seen from the last storable millisecond are compacted and kept.
#[tokio::test]
async fn no_delete_window_deletes_nothing_however_old() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "ancient", "r1", 0).await;
    db.begin_model_call(&start("abandoned", "r1", 1))
        .await
        .expect("begin");
    let never = ModelCallRetention {
        compact_after: ms(COMPACT),
        delete_after: None,
    };
    // 9999-12-31T23:59:59.999Z, the latest time audit.db can store.
    let last_storable_ms = 253_402_300_799_999;

    let got = db
        .gc_model_calls(never, last_storable_ms)
        .await
        .expect("gc");

    assert_eq!(got, report(2, 0));
    assert_eq!(scalar(&dir, "SELECT count(*) FROM model_calls"), 2);
    assert_eq!(model_call_journal(&dir), [(2, 0)]);
}

/// A pass over an empty file journals one row of zeros.
#[tokio::test]
async fn a_pass_on_an_empty_file_journals_a_zero_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;

    let got = db.gc_model_calls(retention(), NOW).await.expect("gc");

    assert_eq!(got, report(0, 0));
    let passes = journal(&dir);
    assert_eq!(passes.len(), 1);
    let (_, runs, calls, audits, compacted, pruned) = &passes[0];
    assert_eq!(
        (*runs, *calls, *audits, *compacted, *pruned),
        (0, 0, 0, 0, 0)
    );
}

/// Each retention that cannot be applied is refused with a typed error, and
/// nothing is written: no body removed, no row marked, no `gc_log` row.
#[tokio::test]
async fn each_refused_retention_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "c1", "r1", 1_000).await;
    let before = call_rows(&dir, "c1");
    let refused = [
        ("a zero compact window", Duration::ZERO, Some(ms(DELETE))),
        (
            "a compact window under one millisecond",
            Duration::from_micros(500),
            None,
        ),
        (
            "a delete window equal to the compact window",
            ms(COMPACT),
            Some(ms(COMPACT)),
        ),
        (
            "a delete window shorter than the compact window",
            ms(COMPACT),
            Some(ms(COMPACT - 1)),
        ),
        (
            "a delete window longer only below one millisecond",
            ms(COMPACT),
            Some(ms(COMPACT) + Duration::from_micros(500)),
        ),
        ("a zero delete window", ms(COMPACT), Some(Duration::ZERO)),
    ];
    for (case, compact_after, delete_after) in refused {
        let err = db
            .gc_model_calls(
                ModelCallRetention {
                    compact_after,
                    delete_after,
                },
                NOW,
            )
            .await
            .expect_err(case);
        assert!(
            matches!(err, AuditError::InvalidModelCallRetention { .. }),
            "{case}: {err:?}"
        );
        assert_eq!(scalar(&dir, "SELECT count(*) FROM gc_log"), 0, "{case}");
        assert_eq!(call_rows(&dir, "c1"), before, "{case}");
    }
}

/// The report equals the `gc_log` row, and both equal what actually left
/// the tables.
#[tokio::test]
async fn the_journal_equals_the_report_and_what_went() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    for (i, started) in [NOW - DELETE - 1, NOW - DELETE - 2, NOW - 40 * DAY]
        .into_iter()
        .enumerate()
    {
        finished_call(&db, &format!("gone-{i}"), "r1", started).await;
    }
    db.begin_model_call(&start("gone-pending", "r1", NOW - 50 * DAY))
        .await
        .expect("begin");
    finished_call(&db, "compact-0", "r1", NOW - COMPACT - 1).await;
    finished_call(&db, "compact-1", "r2", NOW - 20 * DAY).await;
    db.begin_model_call(&start("compact-pending", "r2", NOW - 8 * DAY))
        .await
        .expect("begin");
    finished_call(&db, "keep-0", "r1", NOW).await;
    finished_call(&db, "keep-1", "r2", NOW - COMPACT).await;
    let calls_before = scalar(&dir, "SELECT count(*) FROM model_calls");
    let bodies_before = scalar(&dir, "SELECT count(*) FROM model_call_bodies");

    let got = db.gc_model_calls(retention(), NOW).await.expect("gc");

    assert_eq!(got, report(3, 4));
    let calls_after = scalar(&dir, "SELECT count(*) FROM model_calls");
    let bodies_after = scalar(&dir, "SELECT count(*) FROM model_call_bodies");
    assert_eq!(calls_before - calls_after, 4);
    assert_eq!(bodies_before - bodies_after, 4 + 3);
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_calls WHERE compacted_at IS NOT NULL"
        ),
        3
    );
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_calls WHERE call_id LIKE 'gone-%'"
        ),
        0
    );
    let passes = journal(&dir);
    assert_eq!(passes.len(), 1);
    let (label, runs, calls, audits, compacted, pruned) = &passes[0];
    assert!(label.starts_with("model_calls"), "{label}");
    assert_eq!((*runs, *calls, *audits), (0, 0, 0));
    assert_eq!(
        (*compacted, *pruned),
        (
            got.compacted_model_calls as i64,
            got.pruned_model_calls as i64
        )
    );
}

/// A second pass right after the first finds nothing left to remove and
/// journals zeros; the tables are as the first pass left them.
#[tokio::test]
async fn a_second_pass_right_after_removes_nothing_and_journals_zero() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    finished_call(&db, "gone", "r1", NOW - DELETE - 1).await;
    finished_call(&db, "compact", "r1", NOW - COMPACT - 1).await;
    finished_call(&db, "keep", "r1", NOW - 1).await;
    assert_eq!(
        db.gc_model_calls(retention(), NOW).await.expect("first"),
        report(1, 1)
    );
    let between = (
        rows(&dir, "SELECT * FROM model_calls ORDER BY rowid"),
        rows(&dir, "SELECT * FROM model_call_bodies ORDER BY rowid"),
    );

    let second = db.gc_model_calls(retention(), NOW).await.expect("second");

    assert_eq!(second, report(0, 0));
    assert_eq!(
        (
            rows(&dir, "SELECT * FROM model_calls ORDER BY rowid"),
            rows(&dir, "SELECT * FROM model_call_bodies ORDER BY rowid"),
        ),
        between
    );
    assert_eq!(model_call_journal(&dir), [(1, 1), (0, 0)]);
}

/// A pending call compacted by retention is an abandoned request. A late
/// finish still records its end, stores no response body, and leaves the call
/// compacted; the same finish again joins.
#[tokio::test]
async fn a_late_finish_on_a_compacted_pending_call_records_its_end_without_a_body() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    let started = NOW - COMPACT - 1;
    db.begin_model_call(&start("late", "r1", started))
        .await
        .expect("begin");
    assert_eq!(
        db.gc_model_calls(retention(), NOW).await.expect("gc"),
        report(1, 0)
    );

    let late = end(NOW + 5);
    assert_eq!(
        db.finish_model_call("late", &late)
            .await
            .expect("late finish"),
        ModelCallWrite::Written
    );

    let after = record(&db, "late", "r1").await;
    assert_eq!(after.outcome, ModelCallOutcome::Ok);
    assert_eq!(after.ended_ms, Some(NOW + 5));
    assert_eq!(after.total_tokens, Some(7));
    assert_eq!(after.cost, Some(0.25));
    assert_eq!(after.response_bytes, Some(RESPONSE.len() as i64));
    assert_eq!(after.response_xxh64.as_deref(), Some("00bb"));
    assert_eq!(after.compacted_ms, Some(NOW));
    assert_eq!(
        bodies(&db, "late").await,
        ModelCallBodiesRead::Compacted { compacted_ms: NOW }
    );
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_call_bodies WHERE call_id = 'late'"
        ),
        0
    );
    assert_eq!(
        db.finish_model_call("late", &late).await.expect("replay"),
        ModelCallWrite::Joined
    );
}

/// A late finish on a call retention deleted is refused as a finish without
/// a begin is, and writes nothing.
#[tokio::test]
async fn a_late_finish_on_a_deleted_call_is_refused_as_never_begun() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    db.begin_model_call(&start("gone", "r1", NOW - DELETE - 1))
        .await
        .expect("begin");
    assert_eq!(
        db.gc_model_calls(retention(), NOW).await.expect("gc"),
        report(0, 1)
    );

    let err = db
        .finish_model_call("gone", &end(NOW))
        .await
        .expect_err("deleted");

    assert!(
        matches!(&err, AuditError::ModelCallNotFound { call_id } if call_id == "gone"),
        "{err:?}"
    );
    assert_eq!(call_rows(&dir, "gone"), (Vec::new(), Vec::new()));
}

/// The runs gc reports and journals exactly as before when model calls
/// exist: it touches no model call and its model-call counters stay zero.
#[tokio::test]
async fn the_runs_gc_is_unchanged_when_model_calls_exist() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    db.promote(&agent_run("old", 1_000), &[tool_call(0), tool_call(1)], &[])
        .await
        .expect("old");
    db.promote(&agent_run("young", 9_000), &[tool_call(0)], &[])
        .await
        .expect("young");
    finished_call(&db, "ancient", "old", 1_000).await;
    finished_call(&db, "recent", "young", 9_000).await;
    let model_calls_before = (
        rows(&dir, "SELECT * FROM model_calls ORDER BY rowid"),
        rows(&dir, "SELECT * FROM model_call_bodies ORDER BY rowid"),
    );

    let got = db
        .gc(Retention::Window(Duration::from_millis(2_000)), 10_000)
        .await
        .expect("gc");

    assert_eq!(
        got,
        GcReport {
            pruned_runs: 1,
            pruned_calls: 2,
            pruned_workflow_audits: 0,
        }
    );
    assert_eq!(
        journal(&dir),
        [("window_ms:2000".to_owned(), 1, 2, 0, 0, 0)]
    );
    assert_eq!(
        (
            rows(&dir, "SELECT * FROM model_calls ORDER BY rowid"),
            rows(&dir, "SELECT * FROM model_call_bodies ORDER BY rowid"),
        ),
        model_calls_before
    );
}
