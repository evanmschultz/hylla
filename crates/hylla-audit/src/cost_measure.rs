//! What one MCP tool call's audit costs on a real `audit.db` file: its start
//! row before dispatch and its finish row after, in each journal mode a host
//! could run. A measurement, not a gate: it prints ms per call, and asserts
//! only that every call was recorded.

use super::*;

/// Calls per mode: enough that one slow sync does not move the median.
const CALLS: usize = 500;

#[derive(Clone, Copy, Debug)]
enum Mode {
    /// What `AuditDb::open` gives: written ahead, synced at checkpoints.
    Shipped,
    /// SQLite's defaults: a rollback journal, synced on every commit.
    Rollback,
    /// Written ahead, synced on every commit.
    WalFull,
}

/// The median and 95th-percentile ms of one call's start and finish.
async fn per_call_ms(mode: Mode) -> (f64, f64) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
    let policy = LockPolicy::from_millis(5000, 2, 0, 0).expect("policy");
    let db = AuditDb::open(&path, policy).await.expect("open");
    let (journal, sync) = match mode {
        Mode::Shipped => (None, None),
        Mode::Rollback => (Some("delete"), Some("FULL")),
        Mode::WalFull => (Some("wal"), Some("FULL")),
    };
    db.conn
        .with_conn(move |conn| {
            if let Some(journal) = journal {
                let set: String =
                    conn.query_row(&format!("PRAGMA journal_mode={journal}"), (), |row| {
                        row.get(0)
                    })?;
                assert_eq!(set, journal);
            }
            if let Some(sync) = sync {
                conn.pragma_update(None, "synchronous", sync)?;
            }
            Ok::<_, hylla_sqlite::Fault>(())
        })
        .await
        .expect("mode");
    db.start_live_run(&LiveRunStart {
        run_id: "measure".to_owned(),
        workflow_id: None,
        agent_id: "measure-agent".to_owned(),
        run_kind: "native_mcp".to_owned(),
        step_key: None,
        harness: "measure".to_owned(),
        model: "none".to_owned(),
        started_ms: 10_000,
    })
    .await
    .expect("run");
    let mut samples = Vec::with_capacity(CALLS);
    for i in 0..CALLS {
        let started = std::time::Instant::now();
        let call = db
            .start_live_tool_call(
                "measure",
                &LiveToolCallStart {
                    ts_ms: 12_000,
                    tool_name: "hylla_board_search".to_owned(),
                    args_json: format!(r#"{{"call":{i}}}"#),
                },
            )
            .await
            .expect("start");
        db.finish_live_tool_call(
            "measure",
            call.record.seq,
            &LiveToolCallFinish {
                result_digest: "result-xxh64".to_owned(),
                result_bytes: 17,
                is_error: false,
            },
        )
        .await
        .expect("finish");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let recorded: i64 = db
        .conn
        .with_conn(|conn| {
            Ok::<_, hylla_sqlite::Fault>(conn.query_row(
                "SELECT COUNT(*) FROM tool_calls WHERE run_id = 'measure' AND result_bytes = 17",
                (),
                |row| row.get(0),
            )?)
        })
        .await
        .expect("count");
    assert_eq!(recorded, CALLS as i64, "{mode:?}: every call finished");
    samples.sort_by(f64::total_cmp);
    // A stalled sync shows only in the tail; the median hides it.
    eprintln!(
        "AUDIT_TAIL mode={mode:?} p99_ms={:.3} max_ms={:.3} over_100ms={} over_1s={}",
        samples[CALLS * 99 / 100],
        samples[CALLS - 1],
        samples.iter().filter(|ms| **ms > 100.0).count(),
        samples.iter().filter(|ms| **ms > 1000.0).count(),
    );
    (samples[CALLS / 2], samples[CALLS * 95 / 100])
}

#[tokio::test]
#[ignore = "a measurement on a real file: run with --ignored --nocapture"]
async fn one_tool_calls_audit_cost_in_each_journal_mode() {
    for mode in [Mode::Rollback, Mode::Shipped, Mode::WalFull, Mode::Rollback] {
        let (median, p95) = per_call_ms(mode).await;
        eprintln!("AUDIT_COST mode={mode:?} calls={CALLS} median_ms={median:.3} p95_ms={p95:.3}");
    }
}
