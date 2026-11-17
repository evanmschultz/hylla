//! One audit record per model call, on a real file: written before the send,
//! finished after, read back byte-equal, replayed safely, and written by
//! several handles at once.

use camino::Utf8PathBuf;
use hylla_audit::{
    AuditDb, AuditError, ModelCallBodies, ModelCallBodiesRead, ModelCallEnd, ModelCallOutcome,
    ModelCallStart, ModelCallWrite,
};

/// A request body with escapes, multi-byte text and a newline, so a body that
/// was re-encoded or trimmed on the way would not read back equal.
const REQUEST: &str = "{\"model\":\"m\",\"messages\":[{\"role\":\"user\",\"content\":\"h\\u00e9 \\\"q\\\" ✓\\n\"}]}\n";
const RESPONSE: &str =
    "{\"choices\":[{\"message\":{\"content\":\"svar ✓\"}}],\"usage\":{\"total_tokens\":7}}";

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

/// The stored bodies of `call_id`, which must be stored.
async fn stored_bodies(db: &AuditDb, call_id: &str) -> ModelCallBodies {
    match db.model_call_bodies(call_id).await.expect("bodies") {
        ModelCallBodiesRead::Stored(bodies) => bodies,
        other => panic!("{call_id}: bodies not stored: {other:?}"),
    }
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
        round: Some(2),
        provider: "local".to_owned(),
        model: "m".to_owned(),
        endpoint: "chat/completions".to_owned(),
        started_ms,
        request_body: REQUEST.to_owned(),
        request_xxh64: "00aa".to_owned(),
    }
}

fn end(ended_ms: i64, cost: Option<f64>) -> ModelCallEnd {
    ModelCallEnd {
        ended_ms,
        elapsed_ms: 40,
        outcome: ModelCallOutcome::Ok,
        http_status: Some(200),
        error_detail: None,
        prompt_tokens: Some(5),
        completion_tokens: Some(2),
        total_tokens: Some(7),
        reasoning_tokens: None,
        cost,
        usage_json: Some(r#"{"total_tokens":7}"#.to_owned()),
        response_body: Some(RESPONSE.to_owned()),
        response_xxh64: Some("00bb".to_owned()),
    }
}

/// Begin writes a pending row before the send; finish completes it. Both
/// survive a reopen, and both bodies read back byte-equal.
#[tokio::test]
async fn begin_then_finish_survives_a_reopen_with_both_bodies_byte_equal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    assert_eq!(
        db.begin_model_call(&start("c1", "r1", 1_000))
            .await
            .expect("begin"),
        ModelCallWrite::Written
    );
    let pending = db.model_calls_by_run("r1", None).await.expect("list").items;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].outcome, ModelCallOutcome::Pending);
    assert_eq!(pending[0].ended_ms, None);
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_call_bodies WHERE response_body IS NULL"
        ),
        1,
        "a pending call holds its request and no response"
    );

    assert_eq!(
        db.finish_model_call("c1", &end(1_040, Some(0.25)))
            .await
            .expect("finish"),
        ModelCallWrite::Written
    );
    drop(db);

    let db = open(&dir).await;
    let record = db
        .model_calls_by_run("r1", None)
        .await
        .expect("list")
        .items
        .pop()
        .expect("one call");
    assert_eq!(record.call_id, "c1");
    assert_eq!(record.label, "api");
    assert_eq!(record.workflow_run_id.as_deref(), Some("wf-run-1"));
    assert_eq!((record.attempt, record.round), (Some(1), Some(2)));
    assert_eq!(record.outcome, ModelCallOutcome::Ok);
    assert_eq!((record.started_ms, record.ended_ms), (1_000, Some(1_040)));
    assert_eq!(record.elapsed_ms, Some(40));
    assert_eq!(record.http_status, Some(200));
    assert_eq!(record.total_tokens, Some(7));
    assert_eq!(record.reasoning_tokens, None);
    assert_eq!(record.cost, Some(0.25));
    assert_eq!(record.request_bytes, REQUEST.len() as i64);
    assert_eq!(record.response_bytes, Some(RESPONSE.len() as i64));
    assert_eq!(record.compacted_ms, None);
    assert_eq!(
        db.model_call_bodies("c1").await.expect("bodies"),
        ModelCallBodiesRead::Stored(ModelCallBodies {
            call_id: "c1".to_owned(),
            request_body: REQUEST.to_owned(),
            response_body: Some(RESPONSE.to_owned()),
        })
    );
    // The stored bytes themselves, read past the crate's own decoder.
    let (request, response): (Vec<u8>, Vec<u8>) = raw(&dir)
        .query_row(
            "SELECT CAST(request_body AS BLOB), CAST(response_body AS BLOB) \
             FROM model_call_bodies WHERE call_id = 'c1'",
            (),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("bytes");
    assert_eq!(
        (request.as_slice(), response.as_slice()),
        (REQUEST.as_bytes(), RESPONSE.as_bytes())
    );
}

/// The same begin delivered twice joins one record; a begin under the same id
/// with changed content is refused and the stored call is left as it was.
#[tokio::test]
async fn a_replayed_begin_joins_and_a_changed_one_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    let first = start("c1", "r1", 1_000);
    db.begin_model_call(&first).await.expect("begin");
    assert_eq!(
        db.begin_model_call(&first).await.expect("replay"),
        ModelCallWrite::Joined
    );

    let mut changed = first.clone();
    changed.request_body.push(' ');
    changed.model = "other".to_owned();
    let err = db
        .begin_model_call(&changed)
        .await
        .expect_err("changed content");
    assert!(
        matches!(
            &err,
            AuditError::ModelCallDivergence { call_id, step, fields }
                if call_id == "c1" && *step == "begin"
                    && fields.contains(&"model".to_owned())
                    && fields.contains(&"request_body".to_owned())
        ),
        "{err:?}"
    );
    assert_eq!(scalar(&dir, "SELECT count(*) FROM model_calls"), 1);
    assert_eq!(stored_bodies(&db, "c1").await.request_body, REQUEST);
    assert_eq!(
        db.model_calls_by_run("r1", None).await.expect("list").items[0].model,
        "m"
    );

    // A replayed begin after the finish still joins: it carries what the
    // begin carried, and the finish is not undone.
    db.finish_model_call("c1", &end(1_040, None))
        .await
        .expect("finish");
    assert_eq!(
        db.begin_model_call(&first).await.expect("late replay"),
        ModelCallWrite::Joined
    );
    assert_eq!(
        db.model_calls_by_run("r1", None).await.expect("list").items[0].outcome,
        ModelCallOutcome::Ok
    );
}

/// A finish needs a begun call; a second finish joins only when it carries
/// the same content, and a changed one leaves the first finish in place.
#[tokio::test]
async fn finish_without_begin_and_a_changed_double_finish_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    let err = db
        .finish_model_call("never", &end(1_040, None))
        .await
        .expect_err("never begun");
    assert!(
        matches!(&err, AuditError::ModelCallNotFound { call_id } if call_id == "never"),
        "{err:?}"
    );
    assert_eq!(scalar(&dir, "SELECT count(*) FROM model_calls"), 0);

    db.begin_model_call(&start("c1", "r1", 1_000))
        .await
        .expect("begin");
    let first = end(1_040, Some(0.5));
    db.finish_model_call("c1", &first).await.expect("finish");
    assert_eq!(
        db.finish_model_call("c1", &first).await.expect("replay"),
        ModelCallWrite::Joined
    );

    let mut changed = first.clone();
    changed.outcome = ModelCallOutcome::Status;
    changed.http_status = Some(429);
    changed.response_body = Some("{}".to_owned());
    let err = db
        .finish_model_call("c1", &changed)
        .await
        .expect_err("a different finish");
    assert!(
        matches!(
            &err,
            AuditError::ModelCallDivergence { call_id, step, fields }
                if call_id == "c1" && *step == "finish"
                    && fields.contains(&"outcome".to_owned())
                    && fields.contains(&"response_body".to_owned())
        ),
        "{err:?}"
    );
    let stored = db
        .model_calls_by_run("r1", None)
        .await
        .expect("list")
        .items
        .pop()
        .expect("call");
    assert_eq!(
        (stored.outcome, stored.http_status, stored.cost),
        (ModelCallOutcome::Ok, Some(200), Some(0.5))
    );
    assert_eq!(
        stored_bodies(&db, "c1").await.response_body.as_deref(),
        Some(RESPONSE)
    );

    // An end before the stored start is refused, and the call stays pending.
    db.begin_model_call(&start("c2", "r1", 2_000))
        .await
        .expect("begin c2");
    let err = db
        .finish_model_call("c2", &end(1_999, None))
        .await
        .expect_err("end before start");
    assert!(
        matches!(&err, AuditError::InvalidModelCall { call_id, .. } if call_id == "c2"),
        "{err:?}"
    );
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_calls WHERE call_id = 'c2' AND outcome = 'pending'"
        ),
        1
    );

    // Usage text that is not JSON is a typed refusal; the call stays pending
    // and a valid finish still lands afterwards.
    let mut bad_usage = end(2_040, None);
    bad_usage.usage_json = Some("{not json".to_owned());
    let err = db
        .finish_model_call("c2", &bad_usage)
        .await
        .expect_err("usage that is not JSON");
    assert!(
        matches!(&err, AuditError::InvalidModelCall { call_id, reason }
            if call_id == "c2" && reason.contains("usage_json")),
        "{err:?}"
    );
    assert_eq!(
        scalar(
            &dir,
            "SELECT count(*) FROM model_calls WHERE call_id = 'c2' AND outcome = 'pending'"
        ),
        1
    );
    assert_eq!(
        db.finish_model_call("c2", &end(2_040, None))
            .await
            .expect("valid finish"),
        ModelCallWrite::Written
    );
}

/// A blank required value, or an identity given but blank, is refused before
/// any write, naming the field.
#[tokio::test]
async fn blank_ids_are_refused_with_zero_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    type Blank = fn(&mut ModelCallStart);
    let cases: [(&str, Blank); 6] = [
        ("call_id", |s| s.call_id = String::new()),
        ("call_id", |s| s.call_id = "  ".to_owned()),
        ("label", |s| s.label = String::new()),
        ("run_id", |s| s.run_id = Some(" ".to_owned())),
        ("workflow_run_id", |s| {
            s.workflow_run_id = Some(String::new())
        }),
        ("request_xxh64", |s| s.request_xxh64 = String::new()),
    ];
    for (field, blank) in cases {
        let mut call = start("c-blank", "r1", 1_000);
        blank(&mut call);
        let err = db.begin_model_call(&call).await.expect_err("blank");
        assert!(
            matches!(&err, AuditError::BlankModelCallField { field: f, .. } if f == field),
            "{field}: {err:?}"
        );
    }
    let err = db
        .finish_model_call(" ", &end(1_040, None))
        .await
        .expect_err("blank finish id");
    assert!(
        matches!(&err, AuditError::BlankModelCallField { field, .. } if field == "call_id"),
        "{err:?}"
    );
    assert_eq!(scalar(&dir, "SELECT count(*) FROM model_calls"), 0);
    assert_eq!(scalar(&dir, "SELECT count(*) FROM model_call_bodies"), 0);

    // A call made outside a run names no run: absent is not blank.
    let mut outside = start("c-outside", "r1", 1_000);
    outside.run_id = None;
    outside.workflow_run_id = None;
    db.begin_model_call(&outside)
        .await
        .expect("no run is allowed");
}

/// An unknown cost stays unknown on disk and through the API; a reported zero
/// stays zero. Neither is turned into the other.
#[tokio::test]
async fn an_unknown_cost_stays_null_and_a_zero_cost_stays_zero() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    for (call_id, cost) in [("unknown", None), ("free", Some(0.0))] {
        db.begin_model_call(&start(call_id, "r1", 1_000))
            .await
            .expect("begin");
        db.finish_model_call(call_id, &end(1_040, cost))
            .await
            .expect("finish");
    }
    let conn = raw(&dir);
    let stored = |call_id: &str| -> (String, Option<f64>) {
        conn.query_row(
            "SELECT typeof(cost), cost FROM model_calls WHERE call_id = ?1",
            [call_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("row")
    };
    assert_eq!(stored("unknown"), ("null".to_owned(), None));
    assert_eq!(stored("free"), ("real".to_owned(), Some(0.0)));
    let costs: Vec<_> = db
        .model_calls_by_run("r1", None)
        .await
        .expect("list")
        .items
        .into_iter()
        .map(|call| (call.call_id, call.cost))
        .collect();
    assert!(costs.contains(&("unknown".to_owned(), None)), "{costs:?}");
    assert!(costs.contains(&("free".to_owned(), Some(0.0))), "{costs:?}");

    // A cost no number can be is refused rather than stored as unknown.
    db.begin_model_call(&start("nan", "r1", 1_000))
        .await
        .expect("begin");
    for bad in [f64::NAN, f64::INFINITY, -1.0, -0.0] {
        let err = db
            .finish_model_call("nan", &end(1_040, Some(bad)))
            .await
            .expect_err("bad cost");
        assert!(
            matches!(err, AuditError::InvalidModelCall { .. }),
            "{bad}: {err:?}"
        );
    }
}

/// A listing drains every call of the run or workflow run it names, oldest
/// first; an explicit limit below the count says it cut rows off.
#[tokio::test]
async fn listing_with_a_limit_reports_truncated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir).await;
    for (call_id, run_id, started_ms) in [
        ("c3", "r1", 3),
        ("c1", "r1", 1),
        ("c2", "r1", 2),
        ("x", "r2", 0),
    ] {
        let mut call = start(call_id, run_id, started_ms);
        if run_id == "r2" {
            call.workflow_run_id = Some("wf-run-2".to_owned());
        }
        db.begin_model_call(&call).await.expect("begin");
    }
    let ids = |items: &[hylla_audit::ModelCallRecord]| {
        items.iter().map(|c| c.call_id.clone()).collect::<Vec<_>>()
    };

    let all = db.model_calls_by_run("r1", None).await.expect("all");
    assert_eq!(
        (ids(&all.items), all.truncated),
        (
            vec!["c1".to_owned(), "c2".to_owned(), "c3".to_owned()],
            false
        )
    );
    let cut = db.model_calls_by_run("r1", Some(2)).await.expect("cut");
    assert_eq!(
        (ids(&cut.items), cut.truncated),
        (vec!["c1".to_owned(), "c2".to_owned()], true)
    );
    let exact = db.model_calls_by_run("r1", Some(3)).await.expect("exact");
    assert_eq!((exact.items.len(), exact.truncated), (3, false));

    let by_workflow = db
        .model_calls_by_workflow_run("wf-run-1", Some(1))
        .await
        .expect("by workflow run");
    assert_eq!(
        (ids(&by_workflow.items), by_workflow.truncated),
        (vec!["c1".to_owned()], true)
    );
    let other = db
        .model_calls_by_workflow_run("wf-run-2", None)
        .await
        .expect("other workflow run");
    assert_eq!(
        (ids(&other.items), other.truncated),
        (vec!["x".to_owned()], false)
    );
}

/// Two handles on one file begin calls at the same time, as two processes
/// would; every call lands with its body, and none is lost to the lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_begins_from_two_handles_on_one_file_all_land() {
    const PER_HANDLE: usize = 16;
    let dir = tempfile::tempdir().expect("tempdir");
    let handles = [open(&dir).await, open(&dir).await];
    let mut tasks = Vec::new();
    for (h, db) in handles.iter().enumerate() {
        for n in 0..PER_HANDLE {
            let db = db.clone();
            tasks.push(tokio::spawn(async move {
                db.begin_model_call(&start(&format!("h{h}-c{n}"), "r1", 1_000))
                    .await
            }));
        }
    }
    let mut failures = Vec::new();
    for task in tasks {
        match task.await.expect("task") {
            Ok(ModelCallWrite::Written) => {}
            other => failures.push(format!("{other:?}")),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    let total = (2 * PER_HANDLE) as i64;
    assert_eq!(
        scalar(&dir, "SELECT count(DISTINCT call_id) FROM model_calls"),
        total
    );
    assert_eq!(
        scalar(&dir, "SELECT count(DISTINCT uuid) FROM model_calls"),
        total
    );
    assert_eq!(
        scalar(&dir, "SELECT count(*) FROM model_call_bodies"),
        total
    );
}
