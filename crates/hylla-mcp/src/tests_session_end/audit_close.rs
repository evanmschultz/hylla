//! A session result and its audit close are independent failures. Exercise
//! the real close transaction; supply lock exhaustion as data rather than waiting.
use super::{as_the_cli_prints, live_run};
use crate::{ServeStdioError, close_live_run, finish_session};
use hylla_audit::{AuditDb, AuditError};
use hylla_test_support::sqlite_fault::damage_with;

const ID: &str = "test-session-run";
const NOTHING: &str = "nothing was written to audit.db";
const OPEN: &str = "it stays open in audit.db";
const ELSEWHERE: &str = "it was closed elsewhere in audit.db";
const MISSING: &str = "it is missing from audit.db";

async fn check_lines(closed: ServeStdioError, failed: bool, cause: &str, state: &str) {
    let session = if failed {
        Err(ServeStdioError::ChannelStopped)
    } else {
        Ok(())
    };
    let mut lines = Vec::new();
    let last = finish_session(
        session,
        async |_| Err(closed),
        |error| lines.push(error.to_string()),
    )
    .await
    .expect_err("failed close");
    lines.push(as_the_cli_prints(&last));
    assert_eq!(lines.len(), 1 + usize::from(failed));
    let line = &lines[0];
    assert_eq!(line.matches(ID).count(), 1, "{line}");
    assert_eq!(lines.join("\n").matches(cause).count(), 1, "{lines:?}");
    assert_eq!(line.matches(state).count(), 1, "{line}");
    for other in [NOTHING, OPEN, ELSEWHERE, MISSING] {
        if other != state {
            assert!(!line.contains(other), "{line}");
        }
    }
    assert!(line.contains("could not close audit run"), "{line}");
    assert!(line.ends_with("reconnect (/mcp)"), "{line}");
    assert!(
        !line.contains(['\n', '\r', '<']) && !line.contains("::"),
        "{line}"
    );
    if failed {
        assert!(lines[1].contains("board channel stopped"), "{lines:?}");
        assert!(!line.contains("board channel stopped"), "{lines:?}");
    }
}

#[tokio::test]
async fn serving_closes_the_run_opened_by_the_clients_first_tool_call() {
    let audit = AuditDb::open_in_memory().await.expect("audit");
    let server = super::server().await.with_audit(audit.clone());
    crate::serve_with_audit(server, async |server| {
        let (running, mut client) = super::serve_fixture(server, 64 * 1024).await;
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "hylla_audit_query_agent", "arguments": {"agent_id": "session-end-test"}}
        })).await;
        let reply = client.line().await.expect("tool response");
        assert_eq!(reply["id"], 2, "{reply}");
        assert!(reply.get("result").is_some(), "{reply}");
        drop(client);
        crate::session_ended(running.waiting().await?)
    }).await.expect("clean disconnect");
    let runs = audit
        .runs_by_agent("session-end-test", None)
        .await
        .expect("runs");
    let [run] = runs.items.as_slice() else {
        panic!("expected one session run")
    };
    assert_eq!(run.outcome, "exited");
    assert!(run.ended_ms.is_some());
}

#[tokio::test]
async fn a_session_that_fails_closes_its_audit_run_as_failed() {
    let audit = AuditDb::open_in_memory().await.expect("audit");
    live_run(&audit, ID, 1).await;
    let error = finish_session(
        Err(ServeStdioError::ChannelStopped),
        async |clean| close_live_run(&audit, ID, clean).await,
        |_| panic!("close failed"),
    )
    .await
    .expect_err("channel failure");
    assert!(matches!(error, ServeStdioError::ChannelStopped));
    let row = audit.run(ID).await.expect("read").expect("run");
    assert_eq!(row.outcome, "failed");
    assert!(row.ended_ms.is_some());
}

async fn closed_elsewhere(failed: bool) {
    let audit = AuditDb::open_in_memory().await.expect("audit");
    live_run(&audit, ID, 1).await;
    close_live_run(&audit, ID, true)
        .await
        .expect("other writer");
    let closed = close_live_run(&audit, ID, !failed)
        .await
        .expect_err("already closed");
    check_lines(closed, failed, "is not running", ELSEWHERE).await;
    assert_eq!(
        audit.run(ID).await.expect("read").expect("row").outcome,
        "exited"
    );
}

#[tokio::test]
async fn a_failed_session_whose_audit_run_cannot_close_says_each_failure_once() {
    closed_elsewhere(true).await;
}
#[tokio::test]
async fn a_serve_whose_audit_run_cannot_close_says_why_in_one_plain_line() {
    closed_elsewhere(false).await;
}
#[tokio::test]
async fn a_serve_whose_audit_run_is_gone_says_it_is_missing() {
    let audit = AuditDb::open_in_memory().await.expect("audit");
    let closed = close_live_run(&audit, ID, true).await.expect_err("missing");
    check_lines(closed, false, MISSING, MISSING).await;
}

#[tokio::test]
async fn a_serve_whose_run_has_a_pending_call_says_it_stays_open() {
    let audit = AuditDb::open_in_memory().await.expect("audit");
    live_run(&audit, ID, 1).await;
    audit
        .start_live_tool_call(
            ID,
            &hylla_audit::LiveToolCallStart {
                ts_ms: 2,
                tool_name: "pending".into(),
                args_json: "{}".into(),
            },
        )
        .await
        .expect("call");
    let closed = close_live_run(&audit, ID, true).await.expect_err("pending");
    check_lines(closed, false, "1 pending tool call(s)", OPEN).await;
    assert!(
        audit
            .run(ID)
            .await
            .expect("read")
            .expect("row")
            .ended_ms
            .is_none()
    );
}

async fn damaged(statement: &str, failed: bool, cause: &str, explanation: &str) {
    let dir = tempfile::tempdir().expect("audit folder");
    let file = dir.path().join("audit.db");
    let audit = AuditDb::open(
        camino::Utf8Path::from_path(&file).expect("path"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("audit");
    live_run(&audit, ID, 1).await;
    let _ = damage_with(&file, statement);
    let before = audit.run(ID).await.expect("read").expect("row");
    let closed = close_live_run(&audit, ID, !failed)
        .await
        .expect_err("refused");
    assert!(closed.to_string().contains(explanation), "{closed}");
    check_lines(closed, failed, cause, NOTHING).await;
    assert_eq!(audit.run(ID).await.expect("read").expect("row"), before);
}

#[tokio::test]
async fn a_serve_whose_audit_close_is_refused_says_nothing_was_written() {
    damaged("CREATE TRIGGER refuse_close BEFORE UPDATE OF ended_at ON runs BEGIN SELECT RAISE(ABORT, 'writer refused'); END",false,"writer refused",NOTHING).await;
}

async fn mixed(failed: bool) {
    damaged(
        "UPDATE runs SET outcome = 'exited'",
        failed,
        "has mixed running/terminal columns",
        "its row in audit.db is malformed",
    )
    .await;
}
async fn later(failed: bool) {
    damaged("UPDATE runs SET started_at = '2200-01-01T00:00:00.000Z', ended_at = '2200-01-01T00:00:01.000Z', outcome = 'exited', transcript_xxh64 = 'ef46db3751d8e999'",failed,"ended_ms precedes started_ms","its close was refused").await;
}
#[tokio::test]
async fn a_clean_session_whose_run_row_is_mixed_claims_nothing_about_it() {
    mixed(false).await;
}
#[tokio::test]
async fn a_failed_session_whose_run_row_is_mixed_claims_nothing_about_it() {
    mixed(true).await;
}
#[tokio::test]
async fn a_clean_session_whose_run_closed_with_a_later_start_claims_nothing_about_it() {
    later(false).await;
}
#[tokio::test]
async fn a_failed_session_whose_run_closed_with_a_later_start_claims_nothing_about_it() {
    later(true).await;
}

#[tokio::test]
async fn a_close_that_outwaits_the_declared_lock_says_nothing_was_written() {
    let closed = ServeStdioError::AuditClose {
        run_id: ID.into(),
        outcome: "exited".into(),
        cause: AuditError::LockContended {
            database: "audit.db".into(),
            attempts: 2,
            primary_code: 5,
        },
    };
    assert!(closed.to_string().contains("2 attempts"));
    check_lines(
        closed,
        false,
        "stayed locked by another connection",
        NOTHING,
    )
    .await;
}
