//! The core's audit retention, driven through the test host on a data root in a temp folder.
//!
//! Every time is one the test builds and gives the host, so the host's clock is the test's and
//! nothing here sleeps. Each case removes its folder when it ends.

use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_audit::{AuditDb, GcPass, ModelCallBodiesRead, ModelCallStart, RunMeta};
use hylla_config::{AuditRetentionDays, DataDirs, Provenance, Resolved};
use hylla_runtime::audit_retention::{AUDIT_RETENTION_PIECE, AuditRetention, RetentionPass};
use hylla_runtime::core_host::{CoreRegistry, HostCall, TestHost};
use hylla_settings::SettingsDb;
use serde_json::{Value, json};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The test's clock: day 100 after the epoch.
fn now() -> SystemTime {
    UNIX_EPOCH + DAY * 100
}

fn ms(at: SystemTime) -> i64 {
    let since = at.duration_since(UNIX_EPOCH).expect("after the epoch");
    i64::try_from(since.as_millis()).expect("fits")
}

/// A finished run that started `age` before [`now`].
fn run(id: &str, age: Duration) -> RunMeta {
    let started_ms = ms(now() - age);
    RunMeta {
        run_id: id.to_owned(),
        workflow_id: None,
        agent_id: "agent".to_owned(),
        run_kind: "enrichment".to_owned(),
        step_key: None,
        harness: "claude".to_owned(),
        model: "opus".to_owned(),
        started_ms,
        ended_ms: Some(started_ms + 1_000),
        outcome: "ok".to_owned(),
        usage_json: "{}".to_owned(),
        transcript_xxh64: "deadbeef".to_owned(),
        applied_deny_json: None,
        failure_detail: None,
        workflow_run_id: None,
        output_bytes: None,
    }
}

/// A model call that started `age` before [`now`], holding its request body.
fn model_call(id: &str, age: Duration) -> ModelCallStart {
    ModelCallStart {
        call_id: id.to_owned(),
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
        started_ms: ms(now() - age),
        request_body: "{}".to_owned(),
        request_xxh64: "00aa".to_owned(),
    }
}

fn days(n: u64, provenance: Provenance) -> Resolved<NonZeroU64> {
    Resolved {
        value: NonZeroU64::new(n).expect("not zero"),
        provenance,
    }
}

/// The window `gc_log` names for `n` days.
fn window(n: u64) -> String {
    format!("window_ms:{}", n * 86_400_000)
}

/// The model call windows `gc_log` names for bodies kept `compact` days and calls `n` days.
fn model_call_window(compact: u64, n: u64) -> String {
    format!(
        "model_calls compact_ms:{} delete_ms:{}",
        compact * 86_400_000,
        n * 86_400_000
    )
}

struct Root {
    _dir: tempfile::TempDir,
    dirs: DataDirs,
}

impl Root {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let dirs = DataDirs::under_root(dir.path()).expect("a temp folder is a root");
        Self { _dir: dir, dirs }
    }

    /// The root's `audit.db`, holding `runs`.
    async fn audit_with(&self, runs: &[RunMeta]) -> AuditDb {
        let db = AuditDb::open(
            &self.dirs.audit_db().path,
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("audit.db");
        for run in runs {
            db.promote(run, &[], &[]).await.expect("promote");
        }
        db
    }

    /// Writes `rows` to the root's `settings.db`, as a user's edits would.
    async fn declare(&self, rows: &[(&str, Value)]) {
        let settings = SettingsDb::open(self.dirs.settings_db.path.as_str())
            .await
            .expect("settings.db");
        for (key, value) in rows {
            settings.setting_set(key, value).await.expect("row");
        }
    }

    fn host(&self) -> TestHost {
        let mut registry = CoreRegistry::new();
        Arc::new(AuditRetention::in_data_root(&self.dirs)).register(&mut registry);
        TestHost::new(registry)
    }
}

async fn kept(db: &AuditDb, id: &str) -> bool {
    db.run(id).await.expect("read").is_some()
}

async fn journal(db: &AuditDb) -> Vec<GcPass> {
    db.gc_log(None).await.expect("gc_log").items
}

/// The one piece's wake time, failing on an error.
fn wake(call: &HostCall) -> Option<SystemTime> {
    assert_eq!(call.results.len(), 1, "{call:?}");
    let ran = call.results[0].as_ref().expect("the pass ran");
    assert_eq!(ran.piece, AUDIT_RETENTION_PIECE);
    ran.wake_at
}

/// What the one pass found.
fn found(call: &HostCall) -> RetentionPass {
    assert_eq!(call.notes.len(), 1, "{call:?}");
    call.notes[0]
        .note
        .downcast_ref::<RetentionPass>()
        .expect("a retention note")
        .clone()
}

/// The start pass prunes a run older than the window, keeps a younger one, journals the pass
/// at the host's time and wakes a day later.
#[tokio::test]
async fn the_start_pass_prunes_an_old_run_keeps_a_young_one_and_journals_it() {
    let root = Root::new();
    let db = root
        .audit_with(&[run("old", DAY * 8), run("young", DAY * 6)])
        .await;

    let call = root.host().start(now()).await;

    assert_eq!(wake(&call), Some(now() + DAY));
    assert!(!kept(&db, "old").await);
    assert!(kept(&db, "young").await);
    let passes = journal(&db).await;
    assert_eq!(
        passes
            .iter()
            .map(|pass| (pass.at_ms, pass.retention.clone(), pass.pruned_runs))
            .collect::<Vec<_>>(),
        [
            (ms(now()), window(7), 1),
            (ms(now()), model_call_window(6, 7), 0)
        ]
    );
    assert!(
        matches!(found(&call), RetentionPass::Pruned { retention_days, report, .. }
            if retention_days == days(7, Provenance::Default) && report.pruned_runs == 1),
        "{:?}",
        found(&call)
    );
}

/// A tick before a day has passed runs no pass and asks for the day's end; a tick at it runs
/// the next pass, which prunes a run that grew old in between.
#[tokio::test]
async fn a_tick_within_the_day_runs_no_pass_and_one_a_day_later_does() {
    let root = Root::new();
    let db = root
        .audit_with(&[run("mid", DAY * 13 / 2), run("young", Duration::ZERO)])
        .await;
    let mut host = root.host();
    host.start(now()).await;

    for early in [Duration::from_secs(60), DAY - Duration::from_secs(1)] {
        let call = host.tick(now() + early).await;
        assert_eq!(wake(&call), Some(now() + DAY), "{early:?}");
        assert!(call.notes.is_empty(), "{early:?}: {call:?}");
    }
    assert_eq!(journal(&db).await.len(), 2, "one pass, two journal rows");
    assert!(kept(&db, "mid").await);

    let call = host.tick(now() + DAY).await;
    assert_eq!(wake(&call), Some(now() + DAY * 2));
    assert_eq!(
        journal(&db).await.len(),
        4,
        "two passes, two journal rows each"
    );
    assert!(!kept(&db, "mid").await);
    assert!(kept(&db, "young").await);
}

#[tokio::test]
async fn an_idle_mcp_serve_can_start_its_next_call_after_retention() {
    let root = Root::new();
    let age = DAY * 13 / 2;
    let db = root.audit_with(&[run("finished", age)]).await;
    db.start_live_run(&hylla_audit::LiveRunStart {
        run_id: "open".into(),
        workflow_id: None,
        agent_id: "agent".into(),
        run_kind: "mcp-serve".into(),
        step_key: None,
        harness: "mcp".into(),
        model: String::new(),
        started_ms: ms(now() - age),
    })
    .await
    .expect("open MCP run");

    let mut host = root.host();
    host.start(now()).await;
    let next = now() + DAY;
    assert_eq!(wake(&host.tick(next).await), Some(next + DAY));
    assert!(!kept(&db, "finished").await);
    db.start_live_tool_call(
        "open",
        &hylla_audit::LiveToolCallStart {
            ts_ms: ms(next),
            tool_name: "lookup".into(),
            args_json: "{}".into(),
        },
    )
    .await
    .expect("idle MCP run must accept its next call");
}

/// The window is the store's declaration, read at each pass: a store with no `audit` row, his
/// as it is now, reads the shipped seven; a row of its own sets another.
#[tokio::test]
async fn the_pass_reads_the_stores_window_or_else_the_shipped_seven() {
    for (case, rows, want) in [
        ("no settings.db", None, days(7, Provenance::Default)),
        (
            "a store with no audit row",
            Some(vec![("ingest.split", json!({"max_chars": 900}))]),
            days(7, Provenance::Default),
        ),
        (
            "an audit row of 30 days",
            Some(vec![("audit", json!({"retention_days": 30}))]),
            days(30, Provenance::Settings("audit".into())),
        ),
    ] {
        let root = Root::new();
        if let Some(rows) = &rows {
            root.declare(rows).await;
        }
        let db = root.audit_with(&[run("old", DAY * 8)]).await;

        let call = root.host().start(now()).await;

        let pass = found(&call);
        let RetentionPass::Pruned { retention_days, .. } = &pass else {
            panic!("{case}: {pass:?}");
        };
        assert_eq!(retention_days, &want, "{case}");
        let n = want.value.get();
        assert_eq!(kept(&db, "old").await, n > 8, "{case}");
        assert_eq!(journal(&db).await[0].retention, window(n), "{case}");
    }
}

/// A failed pass is tried again ten minutes later, not a day later. A zero window is refused
/// by its key and nothing is pruned or journalled; a tick within the ten minutes runs no pass,
/// writes no note and asks to be woken at their end; the tick then runs the pass again, which
/// prunes once the row is fixed.
#[tokio::test]
async fn a_failed_pass_is_tried_again_after_ten_minutes() {
    const RETRY: Duration = Duration::from_secs(10 * 60);
    let root = Root::new();
    root.declare(&[("audit", json!({"retention_days": 0}))])
        .await;
    let db = root.audit_with(&[run("old", DAY * 8)]).await;
    let mut host = root.host();

    let call = host.start(now()).await;

    assert_eq!(call.results.len(), 1, "{call:?}");
    let failed = call.results[0].as_ref().expect_err("refused");
    let said = failed.error.to_string();
    assert!(said.contains("audit.retention_days"), "{said}");
    assert!(kept(&db, "old").await);
    assert!(journal(&db).await.is_empty());

    for early in [Duration::from_secs(60), RETRY - Duration::from_secs(1)] {
        let call = host.tick(now() + early).await;
        assert_eq!(wake(&call), Some(now() + RETRY), "{early:?}");
        assert!(call.notes.is_empty(), "{early:?}: {call:?}");
    }
    assert!(journal(&db).await.is_empty());

    root.declare(&[("audit", json!({"retention_days": 7}))])
        .await;
    let call = host.tick(now() + RETRY).await;
    assert_eq!(wake(&call), Some(now() + RETRY + DAY));
    assert!(
        matches!(found(&call), RetentionPass::Pruned { .. }),
        "{:?}",
        found(&call)
    );
    assert!(!kept(&db, "old").await);
}

/// The pass reads its own row of `settings.db` and no other: a row of another component that
/// does not read does not stop it.
#[tokio::test]
async fn a_broken_row_of_another_component_does_not_stop_the_pass() {
    let root = Root::new();
    root.declare(&[("explorer", json!({"no_such_field": 1}))])
        .await;
    let db = root.audit_with(&[run("old", DAY * 8)]).await;

    let call = root.host().start(now()).await;

    assert_eq!(wake(&call), Some(now() + DAY));
    assert!(!kept(&db, "old").await);
}

/// With no `audit.db` there is nothing to prune: the pass says so and makes no file, and no
/// `settings.db` either.
#[tokio::test]
async fn with_no_audit_db_the_pass_makes_no_file() {
    let root = Root::new();

    let call = root.host().start(now()).await;

    assert_eq!(wake(&call), Some(now() + DAY));
    assert_eq!(
        found(&call),
        RetentionPass::NoAuditDb {
            retention_days: Resolved {
                value: AuditRetentionDays::Days(NonZeroU64::new(7).expect("not zero")),
                provenance: Provenance::Default,
            },
        }
    );
    assert!(!root.dirs.audit_db().path.exists());
    assert!(!root.dirs.settings_db.path.exists());
}

/// Stored model calls take the same number: a call older than the window goes whole, one older
/// than the window less a day keeps its row and loses its bodies, a young one keeps both. The
/// pass journals both kinds and its note names each count.
#[tokio::test]
async fn model_calls_go_by_the_same_window_and_lose_their_bodies_a_day_before() {
    let root = Root::new();
    let db = root.audit_with(&[]).await;
    for (id, age) in [("old", DAY * 8), ("mid", DAY * 13 / 2), ("young", DAY)] {
        db.begin_model_call(&model_call(id, age))
            .await
            .expect("model call");
    }

    let call = root.host().start(now()).await;

    assert!(matches!(
        db.model_call_bodies("old").await.expect("read"),
        ModelCallBodiesRead::NotFound
    ));
    assert!(matches!(
        db.model_call_bodies("mid").await.expect("read"),
        ModelCallBodiesRead::Compacted { compacted_ms } if compacted_ms == ms(now())
    ));
    assert!(matches!(
        db.model_call_bodies("young").await.expect("read"),
        ModelCallBodiesRead::Stored(_)
    ));
    let passes = journal(&db).await;
    assert_eq!(passes.len(), 2, "{passes:?}");
    assert_eq!(
        (
            passes[1].retention.clone(),
            passes[1].pruned_model_calls,
            passes[1].compacted_model_calls
        ),
        (model_call_window(6, 7), 1, 1)
    );
    let RetentionPass::Pruned { model_calls, .. } = found(&call) else {
        panic!("{:?}", found(&call));
    };
    assert_eq!(
        (
            model_calls.pruned_model_calls,
            model_calls.compacted_model_calls
        ),
        (1, 1)
    );
    assert!(
        found(&call)
            .to_string()
            .ends_with("pruned_model_calls=1 compacted_model_calls=1"),
        "{}",
        found(&call)
    );
}

/// "forever" prunes nothing, runs or model calls, and the pass says so in its journal line and
/// its note.
#[tokio::test]
async fn forever_prunes_nothing_and_says_so() {
    let root = Root::new();
    root.declare(&[("audit", json!({"retention_days": "forever"}))])
        .await;
    let db = root.audit_with(&[run("old", DAY * 90)]).await;
    db.begin_model_call(&model_call("old-call", DAY * 90))
        .await
        .expect("model call");

    let call = root.host().start(now()).await;

    assert_eq!(wake(&call), Some(now() + DAY));
    assert!(kept(&db, "old").await);
    assert!(matches!(
        db.model_call_bodies("old-call").await.expect("read"),
        ModelCallBodiesRead::Stored(_)
    ));
    let passes = journal(&db).await;
    assert_eq!(
        passes
            .iter()
            .map(|pass| (pass.retention.as_str(), pass.pruned_runs))
            .collect::<Vec<_>>(),
        [("forever", 0)]
    );
    assert_eq!(
        found(&call),
        RetentionPass::KeptForever {
            provenance: Provenance::Settings("audit".into()),
        }
    );
    assert_eq!(
        found(&call).to_string(),
        "retention_days=forever (settings:audit) nothing pruned; journalled"
    );
}
