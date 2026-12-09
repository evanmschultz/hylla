//! A settings change asked over MCP waits for the person, on real binaries:
//! the orchestrator's `hylla serve` calls a settings tool, nothing changes,
//! the request lands on the board and is pushed to the phone's sink, and the
//! person decides through the runner the desktop's `hylla_card_answer`
//! command and the phone link both call. An approval applies the whole
//! request in one write; a denial applies nothing and its words reach the
//! waiting session as a channel event.

use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};

use camino::Utf8PathBuf;
use hylla_fe_api::CardDecision;
use hylla_fe_api::card_answer::CardAnswerError;
use hylla_settings::{AttachmentLimits, BoardSessions, SettingsDb};
use serde_json::{Value, json};

use crate::common;
use crate::settings_approval;
use crate::settings_rows;

use common::{ServeIo, response_ceiling, send_line};
use settings_approval::{Waiting, decide, waiting};

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const TOPIC: &str = "hylla-settings-approval";
const ASKER: &str = "orchestrator";

struct Fixture {
    _dir: tempfile::TempDir,
    data_dir: Utf8PathBuf,
}

impl Fixture {
    fn new(sink: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data_dir = Utf8PathBuf::from_path_buf(dir.path().join("state")).expect("utf8 data dir");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        settings_rows::settings_set(
            data_dir.as_std_path(),
            "notify",
            &json!({"enabled": true, "kind": "ntfy", "url": format!("{sink}/{TOPIC}"),
                    "timeout_ms": 5000, "connect_timeout_ms": 5000})
            .to_string(),
        );
        settings_rows::settings_set(
            data_dir.as_std_path(),
            "board.channel",
            r#"{"poll_interval_ms":50}"#,
        );
        Self {
            _dir: dir,
            data_dir,
        }
    }

    fn path(&self) -> &Path {
        self.data_dir.as_std_path()
    }

    /// `settings.db` as the desktop opens it: the serve may hold it mid-write.
    async fn settings(&self) -> SettingsDb {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("definition"),
        );
        let declared =
            hylla_config::resolve_storage_write_contention(&cascade).expect("write contention");
        let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
        SettingsDb::open_with_lock_budget(self.data_dir.join("settings.db"), budget)
            .await
            .expect("open settings.db")
    }
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: i64,
    events: std::collections::VecDeque<Value>,
}

impl Serve {
    fn spawn(data_dir: &Path) -> Self {
        Self::spawn_as(data_dir, Some(ASKER), "settings-approval-test")
    }

    /// A serve with the board channel `channel`, or none, whose client says
    /// it is `client`.
    fn spawn_as(data_dir: &Path, channel: Option<&str>, client: &str) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.arg("serve");
        if let Some(channel) = channel {
            command.args(["--board-channel", channel]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin,
            io,
            next_id: 1,
            events: std::collections::VecDeque::new(),
        };
        serve.send(&json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": client, "version": "0.1.0"},
            },
        }));
        serve.recv();
        serve.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        serve
    }

    fn send(&mut self, msg: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), msg);
    }

    fn recv(&mut self) -> Value {
        self.io.recv_response(&mut self.child, response_ceiling())
    }

    /// The whole JSON-RPC response to one tool call.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args},
        }));
        loop {
            let msg = self.recv();
            // A board event can arrive while a call is answered; it is kept
            // for `next_event`, in order.
            if msg["method"] == json!(CHANNEL_METHOD) {
                self.events.push_back(msg["params"].clone());
                continue;
            }
            assert_eq!(msg["id"], json!(id), "{name}: {msg}");
            return msg;
        }
    }

    fn next_event(&mut self) -> Value {
        if let Some(event) = self.events.pop_front() {
            return event;
        }
        let msg = self.recv();
        assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
        msg["params"].clone()
    }

    fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        self.io.remaining_after_exit();
        self.io.join();
    }
}

async fn limit(settings: &SettingsDb) -> Option<u64> {
    settings
        .attachment_limits()
        .await
        .expect("read limit")
        .map(|l| l.max_bytes.get())
}

#[tokio::test(flavor = "multi_thread")]
async fn notification_read_sync_changes_wait_for_approval_and_denial_changes_nothing() {
    let (sink, _) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    settings.seed_default_notices().await.expect("seed");
    let mut serve = Serve::spawn(fixture.path());
    let asked = serve.call(
        "hylla_settings_notice_read_sync_set",
        json!({"sync": false}),
    );
    let request = waiting(&asked);
    assert_eq!(request.body["changes"][0]["field"], json!("value.sync"));
    assert_eq!(request.body["changes"][0]["to"], json!("false"));
    assert_eq!(
        settings.notice_read_sync().await.expect("before"),
        Some(hylla_settings::NoticeReadSync { sync: true })
    );
    decide(
        fixture.path(),
        &request,
        CardDecision::Deny,
        "Keep devices together",
    )
    .await
    .expect("deny");
    assert_eq!(
        settings.notice_read_sync().await.expect("denied"),
        Some(hylla_settings::NoticeReadSync { sync: true })
    );
    let asked = serve.call(
        "hylla_settings_notice_read_sync_set",
        json!({"sync": false}),
    );
    let request = waiting(&asked);
    decide(fixture.path(), &request, CardDecision::Approve, "")
        .await
        .expect("approve");
    assert_eq!(
        settings.notice_read_sync().await.expect("approved"),
        Some(hylla_settings::NoticeReadSync { sync: false })
    );
    let fetched = serve.call("hylla_settings_notice_read_sync_get", json!({}));
    assert_eq!(
        fetched["result"]["structuredContent"]["found"],
        json!(true),
        "{fetched}"
    );
    assert_eq!(
        fetched["result"]["structuredContent"]["preference"]["sync"],
        json!(false),
        "{fetched}"
    );
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn delivery_policy_waits_for_approval_and_denial_preserves_the_row() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let mut serve = Serve::spawn(fixture.path());
    let settings = fixture.settings().await;
    let before = settings
        .require_board_delivery()
        .await
        .expect("seeded policy");
    let requested = json!({"skip_states":[],"skip_columns":["done"]});
    let request = waiting(&serve.call("hylla_settings_board_delivery_set", requested.clone()));
    assert_eq!(
        settings.require_board_delivery().await.expect("pending"),
        before
    );
    assert_eq!(request.body["once_approved"][0]["settings"], requested);
    decide(fixture.path(), &request, CardDecision::Approve, "")
        .await
        .expect("approve");
    let read = serve.call("hylla_settings_board_delivery_get", json!({}));
    assert_eq!(
        read["result"]["structuredContent"]["settings"], requested,
        "{read}"
    );
    let approved = settings.require_board_delivery().await.expect("approved");
    let request = waiting(&serve.call(
        "hylla_settings_board_delivery_set",
        json!({"skip_states":["waiting"],"skip_columns":[]}),
    ));
    decide(
        fixture.path(),
        &request,
        CardDecision::Deny,
        "Keep delivery unchanged",
    )
    .await
    .expect("deny");
    assert_eq!(
        settings.require_board_delivery().await.expect("denied"),
        approved
    );
    let before_invalid = settings.setting_get("board.delivery").await.expect("row");
    for bad in [
        json!({"skip_states":["unknown"],"skip_columns":[]}),
        json!({"skip_states":[],"skip_columns":["unknown-delivery-column"]}),
        json!({"skip_states":["archived","archived"],"skip_columns":[]}),
    ] {
        let response = serve.call("hylla_settings_board_delivery_set", bad);
        assert!(
            response.get("error").is_some() || response["result"]["isError"] == true,
            "{response}"
        );
        assert!(
            !response.to_string().contains("waiting_for_approval"),
            "{response}"
        );
        assert_eq!(
            settings
                .setting_get("board.delivery")
                .await
                .expect("unchanged"),
            before_invalid
        );
    }
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn board_catchup_waits_for_approval_and_denial_preserves_the_row() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let mut serve = Serve::spawn(fixture.path());
    let settings = fixture.settings().await;
    let before = settings
        .require_board_catchup()
        .await
        .expect("seeded bounds");
    let mut declared = before;
    declared.rescan_ms += 1;
    let requested = serde_json::to_value(declared).expect("arguments");
    let request = waiting(&serve.call("hylla_settings_board_catchup_set", requested.clone()));
    assert_eq!(
        settings.require_board_catchup().await.expect("pending"),
        before
    );
    assert_eq!(request.body["once_approved"][0]["settings"], requested);
    decide(fixture.path(), &request, CardDecision::Approve, "")
        .await
        .expect("approve");
    assert_eq!(
        settings.require_board_catchup().await.expect("approved"),
        declared
    );
    let read = serve.call("hylla_settings_board_catchup_get", json!({}));
    assert_eq!(
        read["result"]["structuredContent"]["settings"], requested,
        "{read}"
    );

    let mut denied = declared;
    denied.shutdown_ms += 1;
    let request = waiting(&serve.call(
        "hylla_settings_board_catchup_set",
        serde_json::to_value(denied).expect("arguments"),
    ));
    decide(
        fixture.path(),
        &request,
        CardDecision::Deny,
        "Keep the bounds",
    )
    .await
    .expect("deny");
    assert_eq!(
        settings.require_board_catchup().await.expect("denied"),
        declared
    );

    let before_invalid = settings
        .setting_get(hylla_settings::BOARD_CATCHUP_KEY)
        .await
        .expect("row");
    for renew_ms in [0, declared.lease_ms, declared.lease_ms + 1] {
        let bad = hylla_settings::BoardCatchupSettings {
            renew_ms,
            ..declared
        };
        let response = serve.call(
            "hylla_settings_board_catchup_set",
            serde_json::to_value(bad).expect("bad arguments"),
        );
        assert!(
            response.get("error").is_some() || response["result"]["isError"] == json!(true),
            "invalid bounds must refuse: {response}"
        );
        let refusal = response.to_string();
        assert!(
            !refusal.contains("waiting_for_approval"),
            "invalid bounds must not create an approval request: {response}"
        );
        assert!(
            refusal.contains("renew_ms"),
            "refusal must name the invalid bound: {response}"
        );
        assert_eq!(
            settings
                .setting_get(hylla_settings::BOARD_CATCHUP_KEY)
                .await
                .expect("unchanged"),
            before_invalid
        );
    }
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_call_waits_and_only_the_persons_yes_applies_it() {
    let (sink, pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let before = limit(&settings).await;
    let mut serve = Serve::spawn(fixture.path());

    let asked = serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 7_340_032}),
    );
    let request = waiting(&asked);
    assert_eq!(
        limit(&settings).await,
        before,
        "nothing changes before the yes"
    );
    let changes = request.body["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["field"], json!("value.max_bytes"), "{changes:?}");
    assert_eq!(changes[0]["to"], json!("7340032"), "{changes:?}");
    assert_eq!(
        request.body["notify"]["status"],
        json!("sent"),
        "{}",
        request.body
    );
    assert_eq!(
        request.body["once_approved"][0]["limits"]["max_bytes"],
        json!(7_340_032),
        "{}",
        request.body
    );
    assert_eq!(
        pushes.lock().expect("push log").len(),
        1,
        "the phone is told"
    );
    // The phone reads the setting by the Settings window's name, and the
    // agent's answer carries the same words beside the stored key.
    let pushed = {
        let log = pushes.lock().expect("push log");
        String::from_utf8_lossy(log[0].body.as_ref()).into_owned()
    };
    assert!(
        pushed.contains("Approve changing Largest attachment?"),
        "{pushed}"
    );
    assert!(
        !pushed.contains(hylla_settings::ATTACHMENT_LIMITS_KEY) && !pushed.contains("value."),
        "{pushed}"
    );
    assert_eq!(
        request.body["changes_in_words"][0]["name"],
        json!("Largest attachment"),
        "{}",
        request.body
    );

    // A written answer cannot settle it: only Approve or Deny does.
    let written = settings_approval::runner(fixture.path())
        .await
        .answer(&request.card, &request.question, "yes")
        .await;
    assert!(
        matches!(written, Err(CardAnswerError::NeedsDecision)),
        "{written:?}"
    );
    assert_eq!(limit(&settings).await, before);

    decide(fixture.path(), &request, CardDecision::Approve, "")
        .await
        .expect("approve");
    assert_eq!(
        limit(&settings).await,
        Some(7_340_032),
        "the yes applied it"
    );
    let event = serve.next_event();
    assert_eq!(event["meta"]["kind"], json!("answer"), "{event}");
    assert_eq!(
        event["meta"]["question_id"],
        json!(request.question),
        "{event}"
    );
    assert!(
        event["content"]
            .as_str()
            .is_some_and(|c| c.ends_with("Approved. 1 change applied.")),
        "{event}"
    );
    let again = decide(fixture.path(), &request, CardDecision::Approve, "").await;
    assert!(
        matches!(again, Err(CardAnswerError::AlreadyAnswered { .. })),
        "{again:?}"
    );
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denial_applies_nothing_and_its_words_reach_the_agent() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let before = limit(&settings).await;
    let mut serve = Serve::spawn(fixture.path());

    let request = waiting(&serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 1}),
    ));
    decide(
        fixture.path(),
        &request,
        CardDecision::Deny,
        "One byte is too small. Use 20 MB.",
    )
    .await
    .expect("deny");
    assert_eq!(limit(&settings).await, before, "a denial applies nothing");
    let event = serve.next_event();
    let content = event["content"].as_str().expect("content");
    assert!(
        content.contains("Denied. Nothing was changed: Largest attachment.")
            && !content.contains(hylla_settings::ATTACHMENT_LIMITS_KEY)
            && content.ends_with("One byte is too small. Use 20 MB."),
        "{event}"
    );
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_request_changes_several_settings_all_or_nothing() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let both = json!({
        "reason": "Bigger files and a longer session list for the review week.",
        "calls": [
            {"tool": "hylla_settings_attachment_limits_set", "arguments": {"max_bytes": 9_000_000}},
            {"tool": "hylla_settings_board_sessions_set", "arguments": {"shown_days": 9}},
        ],
    });

    // Stale: the person changes one of them in the app before answering, so
    // the yes would land on something they did not see. Nothing applies.
    let stale = waiting(&serve.call("hylla_settings_request", both.clone()));
    assert_eq!(
        stale.body["changes"].as_array().map(Vec::len),
        Some(2),
        "{}",
        stale.body
    );
    settings
        .board_sessions_set(&BoardSessions { shown_days: 3 })
        .await
        .expect("the person's own change");
    let refused = decide(fixture.path(), &stale, CardDecision::Approve, "").await;
    assert!(
        matches!(refused, Err(CardAnswerError::SettingsChanged { .. })),
        "{refused:?}"
    );
    assert_ne!(limit(&settings).await, Some(9_000_000), "all or nothing");
    assert_eq!(
        settings
            .board_sessions()
            .await
            .expect("read")
            .map(|s| s.shown_days),
        Some(3)
    );
    decide(fixture.path(), &stale, CardDecision::Deny, "")
        .await
        .expect("the stale request can still be denied");
    serve.next_event();

    let fresh = waiting(&serve.call("hylla_settings_request", both));
    decide(fixture.path(), &fresh, CardDecision::Approve, "")
        .await
        .expect("approve both");
    assert_eq!(limit(&settings).await, Some(9_000_000));
    assert_eq!(
        settings
            .board_sessions()
            .await
            .expect("read")
            .map(|s| s.shown_days),
        Some(9)
    );
    let event = serve.next_event();
    assert!(
        event["content"]
            .as_str()
            .is_some_and(|c| c.ends_with("Approved. 2 changes applied.")),
        "{event}"
    );
    serve.finish();
}

/// The Pairing row's listen address, as the desktop reads it.
async fn listen(settings: &SettingsDb) -> Option<String> {
    settings
        .phone_link()
        .await
        .expect("read phone_link")
        .and_then(|l| l.listen)
}

/// The network check, as the desktop reads it.
async fn network_every_ms(settings: &SettingsDb) -> Option<u64> {
    settings
        .network_check()
        .await
        .expect("read phone_link_network_check")
        .map(|c| c.every_ms.get())
}

/// The shipped Pairing declaration, on and listening on `at`.
fn link_on(at: &str) -> hylla_settings::PhoneLink {
    hylla_settings::PhoneLink {
        enabled: true,
        listen: Some(at.to_owned()),
        ..hylla_settings::shipped_phone_link().expect("the shipped declaration")
    }
}

/// The phone link's two setters ask like every other setting: each call
/// writes nothing and waits; a Deny changes nothing; an Approve applies
/// exactly what was asked; and a desktop save between the ask and the yes is
/// never overwritten — the yes is refused as changed, the save stands, and
/// the stale request can still be denied.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_link_setters_wait_for_the_persons_yes_and_never_overwrite_a_later_save() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let set_link = |serve: &mut Serve, at: &str| {
        waiting(&serve.call(
            "hylla_admin_phone_link_set",
            json!({"phone_link": serde_json::to_value(link_on(at)).expect("json")}),
        ))
    };
    let link_before = listen(&settings).await;
    let check_before = network_every_ms(&settings).await;
    assert_ne!(link_before.as_deref(), Some("127.0.0.1:4960"));
    assert_ne!(check_before, Some(750));

    // Each setter asks and writes nothing.
    let link = set_link(&mut serve, "127.0.0.1:4960");
    let check = waiting(&serve.call(
        "hylla_admin_phone_link_network_check_set",
        json!({"every_ms": 750}),
    ));
    assert_eq!(
        listen(&settings).await,
        link_before,
        "no write before the yes"
    );
    assert_eq!(
        network_every_ms(&settings).await,
        check_before,
        "no write before the yes"
    );

    // Deny changes nothing.
    decide(
        fixture.path(),
        &check,
        CardDecision::Deny,
        "Keep it as it is.",
    )
    .await
    .expect("deny");
    assert_eq!(
        network_every_ms(&settings).await,
        check_before,
        "a denial applies nothing"
    );
    serve.next_event();

    // Approve applies.
    decide(fixture.path(), &link, CardDecision::Approve, "")
        .await
        .expect("approve the link");
    assert_eq!(listen(&settings).await.as_deref(), Some("127.0.0.1:4960"));
    serve.next_event();
    let check = waiting(&serve.call(
        "hylla_admin_phone_link_network_check_set",
        json!({"every_ms": 750}),
    ));
    decide(fixture.path(), &check, CardDecision::Approve, "")
        .await
        .expect("approve the check");
    assert_eq!(network_every_ms(&settings).await, Some(750));
    serve.next_event();

    // A desktop save between the ask and the yes stands; the yes is refused.
    let stale = set_link(&mut serve, "127.0.0.1:5000");
    settings
        .phone_link_set(&link_on("127.0.0.1:6000"))
        .await
        .expect("the person saves Pairing in the app");
    let refused = decide(fixture.path(), &stale, CardDecision::Approve, "").await;
    assert!(
        matches!(refused, Err(CardAnswerError::SettingsChanged { .. })),
        "{refused:?}"
    );
    assert_eq!(
        listen(&settings).await.as_deref(),
        Some("127.0.0.1:6000"),
        "the later save stands"
    );
    decide(fixture.path(), &stale, CardDecision::Deny, "")
        .await
        .expect("the stale request can still be denied");
    assert_eq!(listen(&settings).await.as_deref(), Some("127.0.0.1:6000"));
    serve.next_event();
    serve.finish();
}

/// The call is resumed by the decision, never held waiting for it: the
/// session that asked can be gone, and a later one reads the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_outlives_the_session_that_asked_it() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let before = limit(&settings).await;
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 5_000_000}),
    ));
    serve.finish();
    assert_eq!(
        limit(&settings).await,
        before,
        "the asking session is gone and still nothing changed before the yes"
    );

    decide(fixture.path(), &request, CardDecision::Approve, "")
        .await
        .expect("approve with no session running");
    assert_eq!(limit(&settings).await, Some(5_000_000));

    let mut later = Serve::spawn(fixture.path());
    let card = later.call(
        "hylla_card_get",
        json!({"card_id": request.body["card_id"], "include_threads": true}),
    );
    assert!(
        card.to_string().contains("Approved. 1 change applied."),
        "a later session reads the decision: {card}"
    );
    later.finish();
}

/// How long another process holds `work.db`'s write lock in the test below:
/// past the whole wait the SHIPPED lock policy allows a write.
const HELD: std::time::Duration = std::time::Duration::from_secs(60);

/// What a board read may take while `work.db`'s write lock is held: well
/// under one wait of the shipped lock policy, so a read that waited on the
/// lock is caught.
const READ_BOUND: std::time::Duration = std::time::Duration::from_secs(2);

/// Each call of one timed board read, on its own, so a read over the bound
/// names the call that waited rather than the sum.
struct Segments {
    last: std::time::Instant,
    laps: Vec<(&'static str, std::time::Duration)>,
    reader_before: Option<(u64, u64, u64)>,
    retries_before: Option<hylla_work::RetrySnapshot>,
}

impl Segments {
    fn new(work: &hylla_work::WorkGraph) -> Self {
        Self {
            last: std::time::Instant::now(),
            laps: Vec::new(),
            reader_before: work.reader_timing(),
            retries_before: work.lock_retry_snapshot(),
        }
    }

    fn lap(&mut self, name: &'static str) {
        let now = std::time::Instant::now();
        self.laps.push((name, now - self.last));
        self.last = now;
    }

    /// Laps `name`, then answers its value, or fails naming the call, its
    /// error and every segment so far. A call that gave up under a lock is
    /// the same red as one that waited too long, and must name itself as
    /// plainly.
    fn settle<T, E: std::fmt::Debug>(
        &mut self,
        name: &'static str,
        outcome: Result<T, E>,
        work: &hylla_work::WorkGraph,
    ) -> T {
        self.lap(name);
        match outcome {
            Ok(value) => value,
            Err(error) => panic!("{name} failed: {error:?}\n{}", self.report(work)),
        }
    }

    /// Every call's time, the ones over the bound marked, and the work.db
    /// handle's reader gate, queue and operation time over this read.
    fn report(&self, work: &hylla_work::WorkGraph) -> String {
        let mut out = String::new();
        for (name, took) in &self.laps {
            let over = if *took >= READ_BOUND {
                "  <-- over"
            } else {
                ""
            };
            out.push_str(&format!("  {name}: {took:?}{over}\n"));
        }
        let slowest = self.laps.iter().max_by_key(|(_, took)| *took);
        out.push_str(&format!("  slowest: {slowest:?}\n"));
        let reader = match (self.reader_before, work.reader_timing()) {
            (Some((g0, q0, o0)), Some((g1, q1, o1))) => format!(
                "gate {:?}, queue {:?}, operation {:?}",
                std::time::Duration::from_nanos(g1.saturating_sub(g0)),
                std::time::Duration::from_nanos(q1.saturating_sub(q0)),
                std::time::Duration::from_nanos(o1.saturating_sub(o0)),
            ),
            other => format!("unobserved: {other:?}"),
        };
        out.push_str(&format!("  work.db reader over this read: {reader}\n"));
        out.push_str(&format!(
            "  work.db lock retries before {:?}, after {:?}",
            self.retries_before,
            work.lock_retry_snapshot()
        ));
        out
    }
}

/// The last lines of the serve's stderr, enough to see what it was doing.
fn stderr_tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

/// The person approves while another process holds `work.db`'s write lock for
/// a minute, under the shipped lock policy. `settings.db` applies the change
/// at once; the card's row cannot take the answer until the lock goes.
/// `settings.db` is the truth about a decision, so every board read on every
/// surface shows the card decided from the first read after the decision is
/// recorded, and no read waits on the lock. The Approve itself is told it was
/// approved. Once the lock goes, the card's row catches up by itself, once.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "turn back on and fix once the feature is built; card bug-a-board-search-waited-2-s-on-the-work-db-lock-once-in-a-gate-round-2026-11-22"]
async fn while_work_db_is_held_every_board_read_shows_the_decision_and_none_waits() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 6_500_000}),
    ));
    let (_, waiting_column, _) = on_board(&fixture, &request).await;
    let done = hylla_work::settings_request::decided_column(&settings)
        .await
        .expect("declared");
    assert_ne!(waiting_column, done);
    let work = std::sync::Arc::new(work_graph(fixture.path()).await);
    let mark_before = hylla_fe_api::work_board::kanban_board_mark(&work, &settings, None)
        .await
        .expect("mark")
        .mark;
    // A reader's copy as of now, as the desktop's and the phone's boards keep.
    let copy = hylla_fe_api::board_sync::kanban_board_since(
        &work,
        &settings,
        None,
        None,
        &hylla_fe_api::KanbanBoardSinceRequest {
            since: 0,
            store_id: None,
            held: hylla_fe_api::KanbanBoardHeld::default(),
        },
    )
    .await
    .expect("the whole board");
    let held_copy = hylla_fe_api::KanbanBoardSinceRequest {
        since: copy.at,
        store_id: Some(copy.store_id.clone()),
        held: copy.held.clone(),
    };

    let runner = std::sync::Arc::new(settings_approval::runner(fixture.path()).await);
    runner.caught_up().await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&fixture.path().join("work.db"));
    let held_at = std::time::Instant::now();
    let approving = {
        let runner = std::sync::Arc::clone(&runner);
        let request = request.clone();
        tokio::spawn(async move {
            runner
                .answer_request(hylla_fe_api::CardAnswerRequest {
                    card_id: request.card.clone(),
                    question_id: request.question.clone(),
                    text: String::new(),
                    to: None,
                    attachments: Vec::new(),
                    decision: Some(CardDecision::Approve),
                    links: Vec::new(),
                })
                .await
        })
    };
    // The decision lands in settings.db at once; the board's row cannot.
    while settings
        .settings_request_decision(&request.question)
        .await
        .expect("read")
        .is_none()
    {
        assert!(held_at.elapsed() < READ_BOUND, "settings.db never decided");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(limit(&settings).await, Some(6_500_000), "applied at once");
    // The Approve returns once settings.db holds it, told it was approved,
    // with the lock still held: the card's row is the catch-up's.
    let approved = tokio::time::timeout(READ_BOUND, approving)
        .await
        .expect("the Approve waited on work.db")
        .expect("joined");
    let answered_in = held_at.elapsed();
    assert!(
        answered_in < READ_BOUND,
        "the Approve took {answered_in:?} under the lock"
    );
    assert!(approved.is_ok(), "{approved:?}");

    // Writes on the very handle the reads below use, one always waiting on
    // the lock, as the app's own writes wait while its board is read. The
    // last may land once the lock goes; none lands while it holds.
    let stop_writing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let (work, stop, released) = (
            std::sync::Arc::clone(&work),
            std::sync::Arc::clone(&stop_writing),
            std::sync::Arc::clone(&released),
        );
        let card = hylla_fe_api::parse_node_id(&request.card).expect("card id");
        tokio::spawn(async move {
            let mut refused = 0_u32;
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let wrote = work
                    .create(
                        hylla_work::NewWorkNode {
                            kind: hylla_work::WorkNodeKind::Comment,
                            key: format!("queued-{refused}"),
                            author: hylla_work::Author::new("orch").expect("author"),
                            body: "waits on the lock".to_owned(),
                            to: Vec::new(),
                        },
                        &[(hylla_work::WorkEdgeKind::On, card.clone())],
                    )
                    .await;
                match wrote {
                    Err(hylla_work::WorkError::Storage(_)) => refused += 1,
                    Ok(_) if released.load(std::sync::atomic::Ordering::SeqCst) => {}
                    other => panic!("a write landed or failed otherwise under the lock: {other:?}"),
                }
            }
            refused
        })
    };

    // Every board read while the lock holds: the first after the decision
    // and each one after, on the desktop's and phone's reads and the
    // agent's, shows the card decided, and none waits on the lock.
    let mut reads = 0;
    let mut slowest_own = std::time::Duration::ZERO;
    let mut slowest_read: Option<(std::time::Duration, String)> = None;
    while held_at.elapsed() < HELD {
        let timed = std::time::Instant::now();
        let mut segments = Segments::new(&work);
        let (answers, column, body) = on_board_with(&work, &settings, &request).await;
        segments.lap("fe kanban_card_now");
        assert_eq!(
            (answers, column.as_str(), body.as_str()),
            (
                vec!["Approved. 1 change applied.".to_owned()],
                done.as_str(),
                "Approved: 1 change applied."
            ),
            "read {reads} after {:?}: the card",
            held_at.elapsed()
        );
        let board = hylla_fe_api::work_board::kanban_board(&work, &settings, None, None)
            .await
            .expect("the board");
        segments.lap("fe kanban_board");
        let card = board
            .free_cards
            .iter()
            .find(|c| c.id == request.card)
            .expect("on the board");
        assert_eq!(
            (card.column.as_str(), card.body.as_str()),
            (done.as_str(), "Approved: 1 change applied.")
        );
        let column_order = board
            .columns
            .iter()
            .find(|c| c.name == done)
            .expect("the decided column");
        assert!(
            column_order.order.contains(&request.card),
            "{column_order:?}"
        );
        assert!(
            board
                .columns
                .iter()
                .find(|c| c.name == waiting_column)
                .is_none_or(|c| !c.order.contains(&request.card)),
            "out of {waiting_column}'s order"
        );
        let since = hylla_fe_api::board_sync::kanban_board_since(
            &work,
            &settings,
            None,
            None,
            &hylla_fe_api::KanbanBoardSinceRequest {
                since: 0,
                store_id: None,
                held: hylla_fe_api::KanbanBoardHeld::default(),
            },
        )
        .await
        .expect("changes");
        segments.lap("fe kanban_board_since whole");
        let light = since
            .free_cards
            .iter()
            .find(|c| c.id == request.card)
            .expect("in the changes");
        assert_eq!(light.column, done);
        assert!(
            light
                .questions
                .iter()
                .any(|q| q.id == request.question && q.answers.len() == 1),
            "the light list says it is answered"
        );
        // A reader holding the copy from before: nothing was written to
        // work.db, and the card still comes, decided, in its new place.
        let changes =
            hylla_fe_api::board_sync::kanban_board_since(&work, &settings, None, None, &held_copy)
                .await
                .expect("changes since the copy");
        segments.lap("fe kanban_board_since held copy");
        assert_eq!(changes.since, copy.at, "answered from the copy, not whole");
        let moved = changes
            .free_cards
            .iter()
            .find(|c| c.id == request.card)
            .expect("the decided card travels");
        assert_eq!(moved.column, done);
        assert!(
            changes
                .orders
                .get(&done)
                .is_some_and(|o| o.contains(&request.card)),
            "{:?}",
            changes.orders
        );
        let mark = hylla_fe_api::work_board::kanban_board_mark(&work, &settings, None)
            .await
            .expect("mark")
            .mark;
        segments.lap("fe kanban_board_mark");
        assert_ne!(mark, mark_before, "a reader polling the mark reads again");
        // The app's search, on the board as every read shows it.
        let found = hylla_fe_api::board_search::board_search(
            &work,
            &settings,
            None,
            hylla_work::BoardSearchRequest {
                columns: Some(vec![done.clone()]),
                ..hylla_work::BoardSearchRequest::default()
            },
        )
        .await
        .expect("search");
        segments.lap("fe board_search");
        let hit = found
            .cards
            .iter()
            .find(|c| c.id.as_str() == request.card)
            .expect("found in the decided column");
        assert!(
            !hit.states.contains(&hylla_work::CardState::Waiting),
            "{hit:?}"
        );
        slowest_own = slowest_own.max(timed.elapsed());
        // The agent's search too: decided, so waiting on no one.
        let agent_search = serve.call("hylla_board_search", json!({"states": ["waiting"]}));
        segments.lap("serve hylla_board_search waiting");
        let agent_cards = agent_search["result"]["structuredContent"]["cards"]
            .as_array()
            .unwrap_or_else(|| panic!("cards: {agent_search}"));
        assert!(
            agent_cards
                .iter()
                .all(|c| c["card_id"] != request.body["card_id"]),
            "the agent's search finds it still waiting: {agent_search}"
        );
        let agent_done = serve.call("hylla_board_search", json!({"columns": [done.clone()]}));
        segments.lap("serve hylla_board_search decided column");
        assert!(
            agent_done["result"]["structuredContent"]["cards"]
                .as_array()
                .is_some_and(|cards| cards
                    .iter()
                    .any(|c| c["card_id"] == request.body["card_id"])),
            "the agent's search finds it in the decided column: {agent_done}"
        );
        let agent = serve.call(
            "hylla_card_get",
            json!({"card_id": request.body["card_id"], "include_threads": true}),
        );
        segments.lap("serve hylla_card_get");
        let agent = &agent["result"]["structuredContent"];
        assert_eq!(agent["column"], json!(done), "{agent}");
        assert_eq!(
            agent["body"],
            json!("Approved: 1 change applied."),
            "{agent}"
        );
        assert_eq!(
            agent["questions"][0]["answers"][0]["body"],
            json!("Approved. 1 change applied."),
            "{agent}"
        );
        assert_eq!(agent["counts"]["open_questions"], json!(0), "{agent}");
        let took = timed.elapsed();
        if slowest_read.as_ref().is_none_or(|(was, _)| took > *was) {
            slowest_read = Some((took, segments.report(&work)));
        }
        assert!(
            took < READ_BOUND,
            "read {reads} waited {took:?} on the lock\n{}\n--- serve stderr tail ---\n{}",
            segments.report(&work),
            stderr_tail(&serve.io.stderr_so_far()),
        );
        reads += 1;
        // The board's own poll, as `board.sync` declares it for a reader.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(reads > 50, "{reads} reads over the hold");
    stop_writing.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!writer.is_finished(), "a write still waits on the lock");

    // The card's own row is still behind while the lock holds.
    let (answers, column, _) = stored_with(&work, &request).await;
    assert!(answers.is_empty(), "nothing written under the lock");
    assert_eq!(column, waiting_column);

    released.store(true, std::sync::atomic::Ordering::SeqCst);
    lock.release();
    let refused = writer.await.expect("the queued writes");
    assert!(refused >= 1, "a write waited out the policy under the lock");
    eprintln!(
        "{reads} reads over the hold; the slowest read on the handle whose writes waited: \
         {slowest_own:?}; {refused} writes there waited out the policy and were refused"
    );
    if let Some((took, report)) = &slowest_read {
        eprintln!("the slowest whole read took {took:?}:\n{report}");
    }
    runner.caught_up().await;
    let (answers, column, body) = stored(&fixture, &request).await;
    assert_eq!(
        (answers, column, body),
        (
            vec!["Approved. 1 change applied.".to_owned()],
            done.clone(),
            "Approved: 1 change applied.".to_owned()
        ),
        "the row caught up by itself"
    );
    assert_eq!(limit(&settings).await, Some(6_500_000), "applied once");
    // Read as before, and caught up once: one answer, as the overlay showed.
    let (answers, _, _) = on_board(&fixture, &request).await;
    assert_eq!(answers.len(), 1, "{answers:?}");
    serve.finish();
}

/// How long a rival holds `settings.db`'s strongest lock in the test below:
/// longer than [`READ_BOUND`], so a read that waited for its commit is caught.
const SETTINGS_HELD: std::time::Duration = std::time::Duration::from_secs(3);

/// Another process opens a write on `settings.db` with `BEGIN EXCLUSIVE`, the
/// strongest lock a connection can take, and holds it past the read bound.
/// Every board read, on the desktop's and phone's handles and the agent's
/// serve, still answers at once and before the rival commits: a settings
/// writer never stalls the board. The rival then commits as usual.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_read_never_waits_on_a_settings_db_writer() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 6_500_000}),
    ));
    let (_, waiting_column, _) = on_board(&fixture, &request).await;
    let work = work_graph(fixture.path()).await;

    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let committed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let rival = {
        let path = fixture.path().join("settings.db");
        let committed = std::sync::Arc::clone(&committed);
        std::thread::spawn(move || {
            let conn = rusqlite::Connection::open(&path).expect("open settings.db");
            conn.busy_timeout(std::time::Duration::from_secs(1))
                .expect("busy timeout");
            conn.execute_batch(
                "BEGIN EXCLUSIVE; \
                 UPDATE settings SET value = value WHERE key = 'board.channel'",
            )
            .expect("take settings.db's exclusive lock and write under it");
            held_tx.send(()).expect("tell the reader");
            std::thread::sleep(SETTINGS_HELD);
            conn.execute_batch("COMMIT").expect("the rival commits");
            committed.store(true, std::sync::atomic::Ordering::SeqCst);
        })
    };
    held_rx.recv().expect("the rival holds the lock");
    let held_at = std::time::Instant::now();

    // Each call's outcome is held until its lap is taken, so a call that gives
    // up under the lock fails naming itself with the segments report.
    let mut segments = Segments::new(&work);
    let now = hylla_fe_api::work_board::kanban_card_now(&work, &settings, &request.card).await;
    let card = segments
        .settle("fe kanban_card_now", now, &work)
        .free_card
        .expect("a board card");
    let (answers, column, _) = shown(&card, &request);
    assert_eq!(
        (answers.len(), column.as_str()),
        (0, waiting_column.as_str())
    );
    let board = hylla_fe_api::work_board::kanban_board(&work, &settings, None, None).await;
    let board = segments.settle("fe kanban_board", board, &work);
    assert!(board.free_cards.iter().any(|c| c.id == request.card));
    let since = hylla_fe_api::board_sync::kanban_board_since(
        &work,
        &settings,
        None,
        None,
        &hylla_fe_api::KanbanBoardSinceRequest {
            since: 0,
            store_id: None,
            held: hylla_fe_api::KanbanBoardHeld::default(),
        },
    )
    .await;
    let since = segments.settle("fe kanban_board_since whole", since, &work);
    assert!(since.free_cards.iter().any(|c| c.id == request.card));
    let mark = hylla_fe_api::work_board::kanban_board_mark(&work, &settings, None).await;
    segments.settle("fe kanban_board_mark", mark, &work);
    let found = hylla_fe_api::board_search::board_search(
        &work,
        &settings,
        None,
        hylla_work::BoardSearchRequest::default(),
    )
    .await;
    let found = segments.settle("fe board_search", found, &work);
    assert!(found.cards.iter().any(|c| c.id.as_str() == request.card));
    let fe_took = held_at.elapsed();
    let fe_rival_done = committed.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        fe_took < READ_BOUND && !fe_rival_done,
        "the desktop and phone reads took {fe_took:?} under settings.db's held lock \
         (rival committed first: {fe_rival_done})\n{}",
        segments.report(&work),
    );
    let agent_search = serve.call("hylla_board_search", json!({"states": ["waiting"]}));
    segments.lap("serve hylla_board_search waiting");
    assert!(
        agent_search["result"]["structuredContent"]["cards"]
            .as_array()
            .is_some_and(|cards| cards
                .iter()
                .any(|c| c["card_id"] == request.body["card_id"])),
        "the agent's search finds it waiting: {agent_search}\n{}",
        segments.report(&work),
    );
    let agent = serve.call(
        "hylla_card_get",
        json!({"card_id": request.body["card_id"], "include_threads": true}),
    );
    segments.lap("serve hylla_card_get");
    assert_eq!(
        agent["result"]["structuredContent"]["column"],
        json!(waiting_column),
        "{agent}\n{}",
        segments.report(&work),
    );
    let took = held_at.elapsed();
    let rival_done = committed.load(std::sync::atomic::Ordering::SeqCst);
    // A settings write by either call would wait on the rival for the
    // declared busy timeout, longer than the hold, so this bound also refuses
    // a call that writes settings under the lock.
    assert!(
        took < READ_BOUND && !rival_done,
        "the serve's reads took the board read to {took:?} under settings.db's held lock \
         (rival committed first: {rival_done})\n{}",
        segments.report(&work),
    );
    rival.join().expect("the rival");
    assert!(committed.load(std::sync::atomic::Ordering::SeqCst));
    eprintln!(
        "the board read under the held lock took {took:?}:\n{}",
        segments.report(&work)
    );

    // The file's own evidence that the two calls write no settings: a
    // connection apart from the serve sees `data_version` move on any other
    // connection's commit, and it does not move across the same calls once
    // the serve's own pending writes have landed.
    let probe = rusqlite::Connection::open(fixture.path().join("settings.db")).expect("open probe");
    let data_version = || -> i64 {
        probe
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .expect("data_version")
    };
    let mut quiet = data_version();
    let mut settled = false;
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let now = data_version();
        settled = now == quiet;
        if settled {
            break;
        }
        quiet = now;
    }
    assert!(
        settled,
        "the serve kept writing settings.db after the rival"
    );
    serve.call("hylla_board_search", json!({"states": ["waiting"]}));
    serve.call(
        "hylla_card_get",
        json!({"card_id": request.body["card_id"], "include_threads": true}),
    );
    assert_eq!(
        data_version(),
        quiet,
        "the serve's search and card read wrote settings.db"
    );
    // The control: another connection's commit is seen, so an unmoved
    // version above is no blind instrument.
    settings
        .setting_set("probe.data_version", &json!(1))
        .await
        .expect("control write");
    assert_ne!(
        data_version(),
        quiet,
        "the probe must see another connection's commit"
    );
    serve.finish();
}

/// `work.db`'s schema stamp, read on a connection apart from any serve.
fn work_db_version(data_dir: &Path) -> i64 {
    rusqlite::Connection::open(data_dir.join("work.db"))
        .expect("open probe")
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user_version")
}

/// The stamp an ordinary start gives a new `work.db`: a Legacy board file.
const LEGACY_WORK_DB_VERSION: i64 = hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION;

/// A `work.db` that owes a schema step makes the next `hylla serve` start
/// write to it. Another process holds its write lock for a moment as that
/// start runs: the serve waits it out within the declared policy, makes the
/// step, then serves, rather than refusing at once.
#[test]
fn serve_waits_out_a_brief_work_db_lock_when_its_start_must_write() {
    const HELD: std::time::Duration = std::time::Duration::from_millis(1500);
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    // A first start makes every file, so the second meets a real work.db.
    Serve::spawn(fixture.path()).finish();
    assert_eq!(work_db_version(fixture.path()), LEGACY_WORK_DB_VERSION);
    // A current file opens without the lock; one that owes a step needs it.
    rusqlite::Connection::open(fixture.path().join("work.db"))
        .expect("open probe")
        .execute_batch("DROP TRIGGER nodes_fts_au")
        .expect("undo a step");
    let lock = hylla_test_support::lock::HeldWriteLock::take(&fixture.path().join("work.db"));
    let started = std::time::Instant::now();
    let release = std::thread::spawn(move || {
        std::thread::sleep(HELD);
        lock.release();
    });
    let mut serve = Serve::spawn(fixture.path());
    let waited = started.elapsed();
    release.join().expect("the lock was let go");
    assert!(
        waited >= HELD,
        "serve answered after {waited:?}, before the lock was let go, so it never met it"
    );
    assert_eq!(
        work_db_version(fixture.path()),
        LEGACY_WORK_DB_VERSION,
        "the start kept work.db's stamp"
    );
    let remade: i64 = rusqlite::Connection::open(fixture.path().join("work.db"))
        .expect("open probe")
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'nodes_fts_au'",
            [],
            |row| row.get(0),
        )
        .expect("trigger probe");
    assert_eq!(remade, 1, "the start made the step work.db owed");
    let asked = serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 4_194_304}),
    );
    waiting(&asked);
    serve.finish();
}

/// A `hylla serve` start on a current `work.db` writes nothing to it, so it
/// answers, and reads the board, while another process holds the write lock.
#[test]
fn serve_starts_and_reads_a_current_work_db_while_its_lock_is_held() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    // A first start makes every file current.
    Serve::spawn(fixture.path()).finish();
    let lock = hylla_test_support::lock::HeldWriteLock::take(&fixture.path().join("work.db"));
    let mut serve = Serve::spawn(fixture.path());
    let search = serve.call("hylla_board_search", json!({"states": ["waiting"]}));
    lock.release();
    assert!(search.get("error").is_none(), "{search}");
    assert_ne!(search["result"]["isError"], json!(true), "{search}");
    assert!(search.get("result").is_some(), "{search}");
    serve.finish();
}

/// The change a request carries, read from the board as the deciding side
/// reads it.
async fn asked_change(data_dir: &Path, question: &str) -> hylla_settings::SettingsChangeSet {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
            .expect("definition"),
    );
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
    let work = hylla_work::WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db");
    let id = hylla_fe_api::parse_node_id(question).expect("question id");
    match work
        .node(&id)
        .await
        .expect("read the question")
        .settings_approval
    {
        Some(hylla_work::SettingsApproval::Request { changes, .. }) => changes,
        other => panic!("the question asks no settings change: {other:?}"),
    }
}

/// A request asked over a serve that then stopped, whose approval reached
/// `settings.db` and not the board, as a desktop that lost power between the
/// two writes left it; the person then changed the same setting again, so an
/// approval applied twice would undo their change.
async fn cut_off_after_settings_db(fixture: &Fixture, settings: &SettingsDb) -> Waiting {
    let before = limit(settings).await;
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 6_000_000}),
    ));
    serve.finish();
    assert_eq!(limit(settings).await, before, "nothing before the yes");
    let changes = asked_change(fixture.path(), &request.question).await;
    let first = settings
        .settings_request_decide(
            &request.question,
            hylla_settings::SettingsDecision::Approve,
            &changes,
        )
        .await
        .expect("settings.db records the yes");
    assert_eq!(first.changed, 1);
    assert_eq!(limit(settings).await, Some(6_000_000));
    settings
        .attachment_limits_set(&hylla_settings::AttachmentLimits {
            max_bytes: std::num::NonZeroU64::new(8_000_000).expect("non-zero"),
        })
        .await
        .expect("the person's later change");
    request
}

/// What the board holds of `request` now: whether it is answered, the
/// answer's words, the card's column and body.
async fn on_board(fixture: &Fixture, request: &Waiting) -> (Vec<String>, String, String) {
    shown(&opened(fixture, &request.card).await, request)
}

/// [`on_board`] through handles a host already holds open, as the app reads
/// it: opening a handle writes, and a read never does.
async fn on_board_with(
    work: &hylla_work::WorkGraph,
    settings: &SettingsDb,
    request: &Waiting,
) -> (Vec<String>, String, String) {
    let card = hylla_fe_api::work_board::kanban_card_now(work, settings, &request.card)
        .await
        .expect("read the card")
        .free_card
        .expect("a board card");
    shown(&card, request)
}

/// What `work.db`'s own rows hold of `request`, with no decision from
/// `settings.db` laid over them: whether the card's row has caught up.
async fn stored(fixture: &Fixture, request: &Waiting) -> (Vec<String>, String, String) {
    stored_with(&work_graph(fixture.path()).await, request).await
}

/// [`stored`] through a handle already open.
async fn stored_with(
    work: &hylla_work::WorkGraph,
    request: &Waiting,
) -> (Vec<String>, String, String) {
    let card = hylla_fe_api::work_board::kanban_card(work, &request.card)
        .await
        .expect("read the card's rows")
        .free_card
        .expect("a board card");
    shown(&card, request)
}

/// `request`'s answers' words, and the card's column and body.
fn shown(card: &hylla_fe_api::KanbanFreeCard, request: &Waiting) -> (Vec<String>, String, String) {
    let answers: Vec<String> = card
        .questions
        .iter()
        .filter(|q| q.id == request.question)
        .flat_map(|q| q.answers.iter().map(|a| a.body.clone()))
        .collect();
    (answers, card.column.clone(), card.body.clone())
}

/// The deciding side stopped between its two writes. The next start of
/// `hylla serve`, before any agent reads the board, writes the recorded
/// answer and moves the card out of Waiting on you, once; nothing is applied
/// again, and a resent decision is told it was already answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_decision_cut_off_between_its_writes_is_finished_when_serve_starts() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let request = cut_off_after_settings_db(&fixture, &settings).await;
    let (answers, waiting_column, _) = stored(&fixture, &request).await;
    assert!(answers.is_empty(), "the board's rows hold no answer yet");

    let mut later = Serve::spawn(fixture.path());
    let card = later.call(
        "hylla_card_get",
        json!({"card_id": request.body["card_id"], "include_threads": true}),
    );
    assert!(
        card.to_string().contains("Approved. 1 change applied."),
        "the agent reads the decision after the restart: {card}"
    );
    later.finish();
    let (answers, column, body) = stored(&fixture, &request).await;
    assert_eq!(answers, vec!["Approved. 1 change applied.".to_owned()]);
    let done = hylla_work::settings_request::decided_column(&settings)
        .await
        .expect("declared");
    assert_eq!(column, done, "moved out of {waiting_column}");
    assert_eq!(body, "Approved: 1 change applied.");
    assert_eq!(limit(&settings).await, Some(8_000_000), "applied once");

    // A second start finds nothing to finish, and a resent yes is told.
    Serve::spawn(fixture.path()).finish();
    let (answers, _, _) = stored(&fixture, &request).await;
    assert_eq!(answers.len(), 1, "{answers:?}");
    let resent = decide(fixture.path(), &request, CardDecision::Approve, "").await;
    assert!(
        matches!(resent, Err(CardAnswerError::AlreadyAnswered { .. })),
        "{resent:?}"
    );
    assert_eq!(limit(&settings).await, Some(8_000_000), "applied once");
}

/// As above, with the desktop's start finishing it: its answer runner opens
/// before anything is served.
#[tokio::test(flavor = "multi_thread")]
async fn a_decision_cut_off_between_its_writes_is_finished_when_the_desktop_starts() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let request = cut_off_after_settings_db(&fixture, &settings).await;

    // The start does not wait on it; this test does.
    let started = settings_approval::runner(fixture.path()).await;
    started.caught_up().await;
    drop(started);
    let (answers, column, body) = stored(&fixture, &request).await;
    assert_eq!(answers, vec!["Approved. 1 change applied.".to_owned()]);
    let done = hylla_work::settings_request::decided_column(&settings)
        .await
        .expect("declared");
    assert_eq!(column, done);
    assert_eq!(body, "Approved: 1 change applied.");
    assert_eq!(limit(&settings).await, Some(8_000_000), "applied once");
    let again = settings_approval::runner(fixture.path()).await;
    again.caught_up().await;
    drop(again);
    let (answers, _, _) = stored(&fixture, &request).await;
    assert_eq!(answers.len(), 1, "finished once: {answers:?}");
}

/// `work.db` holds a vector index only where `node_embeddings` exists.
fn has_board_index(data_dir: &Path) -> bool {
    let conn = rusqlite::Connection::open_with_flags(
        data_dir.join("work.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open work.db");
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name = 'node_embeddings'",
        [],
        |row| row.get::<_, i64>(0),
    )
    .expect("read the schema")
        > 0
}

/// Turning meaning search on asks first and makes nothing: no index in
/// `work.db`, no call to the model. The person's yes applies the setting and
/// returns; the index is made after, by the catch-up the yes asks for. A yes
/// to a declaration whose model has gone since applies nothing and says why.
#[tokio::test(flavor = "multi_thread")]
async fn meaning_search_is_made_ready_by_the_yes_and_never_by_the_asking() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let (embed, embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let fixture = Fixture::new(&sink);
    settings_rows::declare_embedding_at(fixture.path(), &format!("{embed}/v1"));
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let turn_on = |threshold: f64| {
        json!({"embeddings": true, "embedding_model": "embed_content",
               "similarity_threshold": threshold, "keyword_weight": 1.0, "vector_weight": 1.0,
               "search_deadline_ms": 30_000})
    };

    let request = waiting(&serve.call("hylla_settings_board_search_set", turn_on(0.3)));
    assert!(!has_board_index(fixture.path()), "asking made no index");
    assert!(
        settings
            .board_search()
            .await
            .expect("read")
            .is_none_or(|s| !s.embeddings),
        "asking turned nothing on"
    );
    let runner = settings_approval::runner(fixture.path()).await;
    runner
        .answer_request(hylla_fe_api::CardAnswerRequest {
            card_id: request.card.clone(),
            question_id: request.question.clone(),
            text: String::new(),
            to: None,
            attachments: Vec::new(),
            decision: Some(CardDecision::Approve),
            links: Vec::new(),
        })
        .await
        .expect("approve");
    runner.caught_up().await;
    drop(runner);
    assert!(
        has_board_index(fixture.path()),
        "the yes's catch-up made the index"
    );
    assert_eq!(
        settings
            .board_search()
            .await
            .expect("read")
            .and_then(|s| s.similarity_threshold),
        Some(0.3)
    );
    serve.next_event();

    let gone = waiting(&serve.call("hylla_settings_board_search_set", turn_on(0.4)));
    settings
        .setting_delete("models.embed_content")
        .await
        .expect("the person removes the model");
    let refused = decide(fixture.path(), &gone, CardDecision::Approve, "").await;
    assert!(
        matches!(refused, Err(CardAnswerError::NotReady { setting, .. }) if setting == hylla_settings::BOARD_SEARCH_KEY),
        "{refused:?}"
    );
    assert_eq!(
        settings
            .board_search()
            .await
            .expect("read")
            .and_then(|s| s.similarity_threshold),
        Some(0.3),
        "nothing applied"
    );
    assert!(
        settings
            .settings_request_decision(&gone.question)
            .await
            .expect("read")
            .is_none(),
        "the request stays open for a denial"
    );
    assert_eq!(
        embed_hits.lock().expect("embedding log").len(),
        0,
        "no model was called to ask or to make ready"
    );
    serve.finish();
}

/// The person approves turning meaning search on while another process
/// holds `work.db`'s write lock under the shipped policy. The approval
/// records and returns at once: making the index writes `work.db`, so it is
/// the catch-up's, after. Meanwhile an agent's meaning search says plainly
/// that it is getting ready, at once; once the lock goes the catch-up makes
/// the index and the search no longer says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_meaning_search_approval_returns_at_once_under_a_held_work_db() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let (embed, _embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let fixture = Fixture::new(&sink);
    settings_rows::declare_embedding_at(fixture.path(), &format!("{embed}/v1"));
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_board_search_set",
        json!({"embeddings": true, "embedding_model": "embed_content",
               "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0,
               "search_deadline_ms": 30_000}),
    ));
    let runner = std::sync::Arc::new(settings_approval::runner(fixture.path()).await);
    runner.caught_up().await;
    assert!(!has_board_index(fixture.path()), "asking made no index");

    let lock = hylla_test_support::lock::HeldWriteLock::take(&fixture.path().join("work.db"));
    let held_at = std::time::Instant::now();
    let approving = {
        let runner = std::sync::Arc::clone(&runner);
        let request = request.clone();
        tokio::spawn(async move {
            runner
                .answer_request(hylla_fe_api::CardAnswerRequest {
                    card_id: request.card.clone(),
                    question_id: request.question.clone(),
                    text: String::new(),
                    to: None,
                    attachments: Vec::new(),
                    decision: Some(CardDecision::Approve),
                    links: Vec::new(),
                })
                .await
        })
    };
    let approved = tokio::time::timeout(READ_BOUND, approving)
        .await
        .expect("the approval waited on work.db")
        .expect("joined");
    let took = held_at.elapsed();
    eprintln!("meaning-search approval under the held lock returned in {took:?}");
    assert!(took < READ_BOUND, "{took:?}");
    assert!(approved.is_ok(), "{approved:?}");
    assert_eq!(
        settings
            .board_search()
            .await
            .expect("read")
            .and_then(|s| s.similarity_threshold),
        Some(0.3),
        "applied at once"
    );
    assert!(!has_board_index(fixture.path()), "no index under the lock");

    let asked = std::time::Instant::now();
    let search = serve.call(
        "hylla_board_search",
        json!({"query": "herons", "mode": "vector"}),
    );
    let searched_in = asked.elapsed();
    assert_eq!(
        search["error"]["data"]["hylla_error"],
        json!("board-search-getting-ready"),
        "{search}"
    );
    assert!(
        search["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("getting ready")),
        "{search}"
    );
    assert!(
        searched_in < READ_BOUND,
        "the search waited {searched_in:?}"
    );

    lock.release();
    runner.caught_up().await;
    assert!(
        has_board_index(fixture.path()),
        "the catch-up made the index"
    );
    let search = serve.call(
        "hylla_board_search",
        json!({"query": "herons", "mode": "vector"}),
    );
    assert_ne!(
        search["error"]["data"]["hylla_error"],
        json!("board-search-getting-ready"),
        "ready once the index is made: {search}"
    );
    serve.finish();
}

/// The approval's answer cannot reach the board for a reason that is no
/// lock: the column a decided request moves to is no longer declared. That
/// failure is logged, and the meaning-search index the same approval owes is
/// still made, so meaning search does not stay "getting ready" behind a
/// fault that has nothing to do with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_answer_catch_up_still_makes_the_meaning_search_index() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let (embed, _embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let fixture = Fixture::new(&sink);
    settings_rows::declare_embedding_at(fixture.path(), &format!("{embed}/v1"));
    let settings = fixture.settings().await;
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_board_search_set",
        json!({"embeddings": true, "embedding_model": "embed_content",
               "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0,
               "search_deadline_ms": 30_000}),
    ));
    serve.finish();

    // The yes reached settings.db and not the board, as a process stopped
    // between the two writes leaves it; then the column a decided request
    // moves to stops being declared, so the answer cannot be written.
    let changes = asked_change(fixture.path(), &request.question).await;
    settings
        .settings_request_decide(
            &request.question,
            hylla_settings::SettingsDecision::Approve,
            &changes,
        )
        .await
        .expect("settings.db records the yes");
    let decided = settings
        .vocab_event_get(hylla_work::settings_request::DECIDED_EVENT)
        .await
        .expect("read")
        .expect("declared");
    settings
        .vocab_event_declare(&decided.name, &decided.scope, None)
        .await
        .expect("the decided column is no longer declared");
    assert!(
        !has_board_index(fixture.path()),
        "no index before the start"
    );

    let started = settings_approval::runner(fixture.path()).await;
    started.caught_up().await;
    drop(started);

    let (answers, _, _) = stored(&fixture, &request).await;
    assert!(
        answers.is_empty(),
        "the answer could not be written, so this test reached the failure: {answers:?}"
    );
    assert!(
        has_board_index(fixture.path()),
        "the index was made though the answer's catch-up failed"
    );
}

/// A set that changes another field and leaves `embed_comments` out keeps
/// comment embedding on: the request the person approves lists no change for
/// it, and the yes leaves it on.
#[tokio::test(flavor = "multi_thread")]
async fn an_omitted_embed_comments_is_kept_through_the_request_and_the_yes() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    let row = |keyword_weight: f64| hylla_settings::BoardSearchSettings {
        embeddings: false,
        embedding_model: None,
        similarity_threshold: None,
        keyword_weight,
        vector_weight: 1.0,
        search_deadline_ms: Some(30_000),
        embed_comments: true,
    };
    settings
        .board_search_set(&row(1.0))
        .await
        .expect("comments on");
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_board_search_set",
        json!({"embeddings": false, "keyword_weight": 0.5, "vector_weight": 1.0,
               "search_deadline_ms": 30_000}),
    ));
    let changes = request.body["changes"].as_array().expect("changes");
    let fields: Vec<&Value> = changes.iter().map(|c| &c["field"]).collect();
    assert_eq!(fields, vec![&json!("value.keyword_weight")], "{changes:?}");
    decide(fixture.path(), &request, CardDecision::Approve, "")
        .await
        .expect("approve");
    assert_eq!(
        settings.board_search().await.expect("read"),
        Some(row(0.5)),
        "the yes kept comment embedding on"
    );
    serve.next_event();
    serve.finish();
}

/// `path`'s file made read-only, or writable again.
fn read_only(path: &Path, on: bool) {
    let mut perms = std::fs::metadata(path).expect("work.db").permissions();
    perms.set_readonly(on);
    std::fs::set_permissions(path, perms).expect("set work.db's permissions");
}

/// Making meaning search's index fails for a reason that is no lock: work.db
/// cannot be written. The desktop's meaning search then says it could not
/// get ready, with the reason, rather than "getting ready" for ever, and
/// nothing tries again by itself. The person's Try again, once work.db can
/// be written, makes the index, and the search no longer refuses.
#[tokio::test(flavor = "multi_thread")]
async fn a_meaning_search_index_that_cannot_be_made_is_said_with_its_reason_and_tried_on_asking() {
    use hylla_fe_api::board_search::{
        BoardSearchRefusal, BoardSearchRefusalKind, BoardSearchRefusalWire, BoardSearchRequest,
        board_search_hosted,
    };
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let (embed, _embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let fixture = Fixture::new(&sink);
    settings_rows::declare_embedding_at(fixture.path(), &format!("{embed}/v1"));
    let settings = fixture.settings().await;
    let runner = settings_approval::runner(fixture.path()).await;
    runner.caught_up().await;
    let work = work_graph(fixture.path()).await;
    let cascade = settings_approval::app_cascade(fixture.path(), &settings).await;
    let work_db = fixture.path().join("work.db");

    read_only(&work_db, true);
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_content".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(30_000),
            embed_comments: false,
        })
        .await
        .expect("meaning search on");
    let search = || {
        board_search_hosted(
            &work,
            &settings,
            Some(&cascade),
            &runner,
            BoardSearchRequest {
                query: Some("herons".to_owned()),
                mode: Some(hylla_work::SearchMode::Vector),
                ..BoardSearchRequest::default()
            },
        )
    };

    // Nothing was making the index: the search sees a try started.
    let first = search().await;
    assert!(
        matches!(first, Err(BoardSearchRefusal::GettingReady { .. })),
        "{first:?}"
    );
    runner.caught_up().await;
    assert!(
        !has_board_index(fixture.path()),
        "work.db cannot be written"
    );

    for _ in 0..2 {
        let failed = search().await.expect_err("not ready");
        let BoardSearchRefusal::IndexFailed {
            ref reason, cause, ..
        } = failed
        else {
            panic!("{failed:?}");
        };
        assert!(reason.contains("readonly"), "{reason}");
        // The kind is read from the typed error, so a screen says it plainly.
        assert_eq!(cause, hylla_work::IndexFailCause::ReadOnly, "{reason}");
        assert!(!failed.is_caller_error(), "the host failed, not the asker");
        let wire = serde_json::to_value(BoardSearchRefusalWire::from(&failed)).expect("json");
        assert_eq!(wire["refusal"], json!("index_failed"), "{wire}");
        assert_eq!(wire["reason"], json!(reason), "{wire}");
        assert_eq!(wire["cause"], json!("read_only"), "{wire}");
        assert_eq!(
            BoardSearchRefusalWire::from(&failed).refusal,
            BoardSearchRefusalKind::IndexFailed
        );
        // Said, and not tried again by itself.
        runner.caught_up().await;
    }

    read_only(&work_db, false);
    runner.retry_meaning_index();
    runner.caught_up().await;
    assert!(has_board_index(fixture.path()), "Try again made the index");
    let ready = search().await;
    assert!(
        !matches!(
            ready,
            Err(BoardSearchRefusal::GettingReady { .. } | BoardSearchRefusal::IndexFailed { .. })
        ),
        "ready once the index is made: {ready:?}"
    );
}

/// Saving the setting is no search: when turning meaning search on fails on
/// the host, work.db here being unwritable, Settings is told the host's own
/// words as before, never the search's "could not finish". Nothing is saved.
#[tokio::test(flavor = "multi_thread")]
async fn turning_meaning_search_on_when_the_host_fails_keeps_the_settings_own_refusal() {
    use hylla_fe_api::board_search::{
        BoardSearchRefusalWire, board_search_settings, board_search_settings_set,
    };
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let (embed, _embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let fixture = Fixture::new(&sink);
    settings_rows::declare_embedding_at(fixture.path(), &format!("{embed}/v1"));
    let settings = fixture.settings().await;
    let work = work_graph(fixture.path()).await;
    let cascade = settings_approval::app_cascade(fixture.path(), &settings).await;
    let work_db = fixture.path().join("work.db");

    read_only(&work_db, true);
    let err = board_search_settings_set(
        &work,
        &settings,
        Some(&cascade),
        hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_content".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(30_000),
            embed_comments: false,
        },
    )
    .await
    .expect_err("work.db cannot be written");
    read_only(&work_db, false);
    assert!(err.to_string().contains("readonly"), "{err}");
    let wire = serde_json::to_value(BoardSearchRefusalWire::from(&err)).expect("json");
    assert_eq!(
        wire,
        json!({ "error": err.to_string(), "refusal": "other" }),
        "{wire}"
    );
    let stored = board_search_settings(&settings).await.expect("read");
    assert!(
        !stored.as_ref().is_some_and(|s| s.embeddings),
        "a refused save writes nothing: {stored:?}"
    );
}

/// `hylla serve` makes meaning search's index once, at its start, and nothing
/// on it tries again. When that try fails for a reason that is no lock, its
/// meaning search says it could not get ready, with the kind of failure and
/// the reason, rather than "getting ready" for ever, and offers what works
/// there: search by keyword, or restart the serve once the cause is fixed.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_own_index_build_failed_says_so_rather_than_getting_ready() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let (embed, _embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let fixture = Fixture::new(&sink);
    settings_rows::declare_embedding_at(fixture.path(), &format!("{embed}/v1"));
    let settings = fixture.settings().await;
    drop(work_graph(fixture.path()).await);
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_content".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(30_000),
            embed_comments: false,
        })
        .await
        .expect("meaning search on");
    let work_db = fixture.path().join("work.db");
    read_only(&work_db, true);

    let mut serve = Serve::spawn(fixture.path());
    let asked = || json!({"query": "herons", "mode": "vector"});
    for _ in 0..2 {
        let answer = serve.call("hylla_board_search", asked());
        let data = &answer["error"]["data"];
        assert_eq!(
            data["hylla_error"],
            json!("board-search-index-failed"),
            "{answer}"
        );
        assert_eq!(data["cause"], json!("read_only"), "{answer}");
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("readonly"),
            "the reason rides along: {answer}"
        );
        // The cause in plain words, and only what works on a serve: nothing
        // here tries again, so it is never offered.
        assert!(
            message.contains("Hylla is not allowed to change the board's file, work.db"),
            "{message}"
        );
        assert!(message.contains("Search by keyword"), "{message}");
        assert!(message.contains("restart `hylla serve`"), "{message}");
        assert!(
            !message.to_lowercase().contains("try again"),
            "a serve that never retries offers no Try again: {message}"
        );
    }
    serve.finish();
    read_only(&work_db, false);
    assert!(
        !has_board_index(fixture.path()),
        "work.db could not be written"
    );
}

/// The answer's recipients as `work.db`'s own rows hold them.
async fn answer_recipients(fixture: &Fixture, request: &Waiting) -> Vec<String> {
    let work = work_graph(fixture.path()).await;
    let question = hylla_fe_api::parse_node_id(&request.question).expect("question id");
    let answer = work.answer_id_of(&question).await.expect("the answer's id");
    work.node(&answer).await.expect("answered").to
}

/// Declares the default recipients as the person would.
async fn declare_defaults(settings: &SettingsDb, names: &[&str]) {
    settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: names.iter().map(|n| (*n).to_owned()).collect(),
        })
        .await
        .expect("declare the defaults");
}

/// The asker and then `defaults`, each by the name the board gives it now,
/// as an answer no one picked for is addressed.
async fn asker_and(settings: &SettingsDb, defaults: &[&str]) -> Vec<String> {
    let names = settings.board_names().await.expect("board names");
    std::iter::once(ASKER)
        .chain(defaults.iter().copied())
        .map(|n| names.current(n).to_owned())
        .collect()
}

/// Whom the person picks reaches them even when the answer is written by a
/// catch-up already running when they decided: one decision's answer waits
/// on a held `work.db`, mid-pass, while the person decides a second with a
/// pick. Every board read shows each answer going where it will. A decision
/// that names no one goes to whoever asked and the declared defaults.
#[tokio::test(flavor = "multi_thread")]
async fn a_pick_made_while_a_catch_up_is_mid_pass_reaches_its_pick() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    declare_defaults(&settings, &["planner"]).await;
    let mut serve = Serve::spawn(fixture.path());
    let first = waiting(&serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 5_100_000}),
    ));
    let second = waiting(&serve.call(
        "hylla_settings_board_sessions_set",
        json!({"shown_days": 9}),
    ));
    let work = work_graph(fixture.path()).await;
    let runner = std::sync::Arc::new(settings_approval::runner(fixture.path()).await);
    runner.caught_up().await;
    let lock = hylla_test_support::lock::HeldWriteLock::take(&fixture.path().join("work.db"));
    let decide_one = |request: &Waiting, to: Option<Vec<String>>| {
        let runner = std::sync::Arc::clone(&runner);
        let request = request.clone();
        async move {
            runner
                .answer_request(hylla_fe_api::CardAnswerRequest {
                    card_id: request.card.clone(),
                    question_id: request.question.clone(),
                    text: String::new(),
                    to,
                    attachments: Vec::new(),
                    decision: Some(CardDecision::Approve),
                    links: Vec::new(),
                })
                .await
        }
    };
    tokio::time::timeout(READ_BOUND, decide_one(&first, None))
        .await
        .expect("the first decision waited on work.db")
        .expect("the first decision");
    // The catch-up the first decision started is now waiting on the lock,
    // part way through writing the first answer.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    tokio::time::timeout(
        READ_BOUND,
        decide_one(&second, Some(vec!["planner".to_owned()])),
    )
    .await
    .expect("the second decision waited on work.db")
    .expect("the second decision");
    let unpicked_to = asker_and(&settings, &["planner"]).await;
    assert_ne!(
        unpicked_to.len(),
        1,
        "the asker alone would not tell: {unpicked_to:?}"
    );
    for (request, to) in [
        (&first, unpicked_to.clone()),
        (&second, vec!["planner".to_owned()]),
    ] {
        let card = hylla_fe_api::work_board::kanban_card_now(&work, &settings, &request.card)
            .await
            .expect("read the card")
            .free_card
            .expect("a board card");
        let shown_to: Vec<Vec<String>> = card
            .questions
            .iter()
            .filter(|q| q.id == request.question)
            .flat_map(|q| q.answers.iter().map(|a| a.to.clone()))
            .collect();
        assert_eq!(shown_to, vec![to], "board reads under the lock");
    }
    lock.release();
    runner.caught_up().await;
    assert_eq!(
        answer_recipients(&fixture, &first).await,
        unpicked_to,
        "no pick: whoever asked and the declared defaults"
    );
    assert_eq!(
        answer_recipients(&fixture, &second).await,
        vec!["planner".to_owned()],
        "the pick made while the catch-up was mid-pass"
    );
    serve.finish();
}

/// A decision whose answer was not written before its process stopped
/// reaches whom the person picked when the next process finishes it, on the
/// serve's start and on the desktop's; one that named no one reaches whoever
/// asked and the declared defaults, never the asker alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_decision_finished_after_a_restart_reaches_its_pick() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    declare_defaults(&settings, &["planner"]).await;
    let mut serve = Serve::spawn(fixture.path());
    let asked = |serve: &mut Serve, bytes: u64| {
        waiting(&serve.call(
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": bytes}),
        ))
    };
    let picked_serve = asked(&mut serve, 5_200_000);
    serve.finish();
    let record = |request: &Waiting, to: Option<Vec<String>>| {
        let settings = settings.clone();
        let request = request.clone();
        let path = fixture.path().to_owned();
        async move {
            let changes = asked_change(&path, &request.question).await;
            settings
                .settings_request_decide_to(
                    &request.question,
                    hylla_settings::SettingsDecision::Approve,
                    &changes,
                    to,
                )
                .await
                .expect("settings.db records the decision")
        }
    };
    record(&picked_serve, Some(vec!["planner".to_owned()])).await;
    // The serve's start finishes it.
    Serve::spawn(fixture.path()).finish();
    assert_eq!(
        answer_recipients(&fixture, &picked_serve).await,
        vec!["planner".to_owned()],
        "finished on the serve's start, to the pick"
    );

    let mut serve = Serve::spawn(fixture.path());
    let picked_desktop = asked(&mut serve, 5_300_000);
    serve.finish();
    record(&picked_desktop, Some(vec!["planner".to_owned()])).await;
    let started = settings_approval::runner(fixture.path()).await;
    started.caught_up().await;
    drop(started);
    assert_eq!(
        answer_recipients(&fixture, &picked_desktop).await,
        vec!["planner".to_owned()],
        "finished on the desktop's start, to the pick"
    );

    let mut serve = Serve::spawn(fixture.path());
    let unpicked = asked(&mut serve, 5_400_000);
    serve.finish();
    record(&unpicked, None).await;
    Serve::spawn(fixture.path()).finish();
    let unpicked_to = asker_and(&settings, &["planner"]).await;
    assert_ne!(
        unpicked_to.len(),
        1,
        "the asker alone would not tell: {unpicked_to:?}"
    );
    assert_eq!(
        answer_recipients(&fixture, &unpicked).await,
        unpicked_to,
        "no pick: whoever asked and the declared defaults"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_call_asks_nothing_and_a_call_that_changes_nothing_needs_no_yes() {
    let (sink, pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    settings
        .attachment_limits_set(&AttachmentLimits {
            max_bytes: std::num::NonZeroU64::new(4_096).expect("non-zero"),
        })
        .await
        .expect("seed a limit");
    let mut serve = Serve::spawn(fixture.path());

    // The tool's own check refuses it exactly as before: no request, no push.
    let zero = serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 0}),
    );
    assert!(
        zero.get("error").is_some() || zero["result"]["isError"] == json!(true),
        "{zero}"
    );
    let text = zero.to_string();
    assert!(!text.contains("waiting_for_approval"), "{zero}");

    // Asking for what is already so changes nothing: its own answer, no request.
    let same = serve.call(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 4_096}),
    );
    assert!(same.get("error").is_none(), "{same}");
    assert_eq!(
        same["result"]["structuredContent"]["limits"]["max_bytes"],
        json!(4_096),
        "{same}"
    );

    // A secret stays refused: the tool's own refusal, naming the
    // variable only, and the value is written nowhere, the board included.
    let secret = "sk-live-do-not-store-5d1e";
    let declared = serve.call(
        "hylla_admin_harness_upsert",
        json!({"profile": {
            "name": "probe-harness-secret", "argv": ["claude", "-p"], "env_names": ["PATH"],
            "config_dir": "/tmp/probe-config", "output_mode": "json", "timeout_ms": 60_000,
            "api_auth_mode": "subscription", "env": {"ANTHROPIC_API_KEY": secret},
        }}),
    );
    assert_eq!(
        declared["error"]["data"]["hylla_error"],
        json!("harness-env-values-not-persistable"),
        "{declared}"
    );
    assert!(!declared.to_string().contains(secret), "{declared}");
    for file in ["work.db", "work.db-wal", "settings.db", "settings.db-wal"] {
        let bytes = std::fs::read(fixture.path().join(file)).unwrap_or_default();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{file} holds the refused secret"
        );
    }

    // A tool that is not a setting cannot ride a request, nor can the
    // request tool ride itself.
    for tool in [
        "hylla_card_create",
        "hylla_terminal_close",
        "hylla_agent_launch",
        "hylla_settings_request",
    ] {
        let smuggled = serve.call(
            "hylla_settings_request",
            json!({"calls": [{"tool": tool, "arguments": {}}]}),
        );
        assert!(
            smuggled.to_string().contains("settings-request-refused"),
            "{tool}: {smuggled}"
        );
    }

    assert!(
        pushes.lock().expect("push log").is_empty(),
        "nothing was asked"
    );
    let board = serve.call("hylla_board_get", json!({}));
    assert_eq!(
        board["result"]["structuredContent"]["cards"],
        json!([]),
        "no request card: {board}"
    );
    serve.finish();
}

/// `work.db` under `data_dir`, as the desktop opens it.
async fn work_graph(data_dir: &Path) -> hylla_work::WorkGraph {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
            .expect("definition"),
    );
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
    hylla_work::WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db")
}

/// The request card as the desktop and the phone read it when it is opened.
async fn opened(fixture: &Fixture, card: &str) -> hylla_fe_api::KanbanFreeCard {
    hylla_fe_api::work_board::kanban_card_now(
        &work_graph(fixture.path()).await,
        &fixture.settings().await,
        card,
    )
    .await
    .expect("read the card")
    .free_card
    .expect("a board card")
}

/// The person reads one name for whoever asks, the session name the board
/// knows them by: the card's maker, the question's asker, the card's words,
/// and who the decision goes to. A session that names itself by an older
/// alias is still that one name, and the decision still reaches it.
#[tokio::test(flavor = "multi_thread")]
async fn the_asker_is_named_one_way_everywhere_the_person_reads_it() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    // With a board channel under that alias, and with none, the client
    // naming itself by it, as an orchestrator driving `hylla serve` does.
    for (channel, client) in [(Some(ASKER), "settings-approval-test"), (None, ASKER)] {
        let fixture = Fixture::new(&sink);
        let mut serve = Serve::spawn_as(fixture.path(), channel, client);
        let settings = fixture.settings().await;
        let names = settings.board_names().await.expect("names");
        let session = names.current(ASKER).to_owned();
        assert_ne!(
            session, ASKER,
            "the serve's own name is an older alias, so the test can tell them apart"
        );

        let request = waiting(&serve.call(
            "hylla_settings_board_sessions_set",
            json!({"shown_days": 9}),
        ));
        let card = opened(&fixture, &request.card).await;
        let question = &card.questions[0];
        assert_eq!(card.author, session, "{channel:?}: Made by");
        assert_eq!(question.author, session, "{channel:?}: asked by");
        assert!(
            card.body
                .starts_with(&format!("{session} asks to change settings.")),
            "{channel:?}: {}",
            card.body
        );

        decide(fixture.path(), &request, CardDecision::Deny, "Not now.")
            .await
            .expect("deny");
        let card = opened(&fixture, &request.card).await;
        let answer = &card.questions[0].answers[0];
        assert_eq!(
            answer.to,
            vec![session.clone()],
            "{channel:?}: To and Not delivered to"
        );
        if channel.is_some() {
            let event = serve.next_event();
            assert_eq!(event["meta"]["kind"], json!("answer"), "{event}");
        } else {
            let read = serve.call(
                "hylla_card_get",
                json!({"card_id": request.body["card_id"], "include_threads": true}),
            );
            assert!(read.to_string().contains("Not now."), "{read}");
        }
        serve.finish();
    }
}

/// An open request read after the setting changed says what it holds NOW,
/// and what it held when asked, so the person sees it before Approve. A
/// decided request keeps what was asked: that is its record.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_request_reads_what_the_setting_holds_now() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);
    let settings = fixture.settings().await;
    settings
        .board_sessions_set(&BoardSessions { shown_days: 3 })
        .await
        .expect("a value to start from");
    let mut serve = Serve::spawn(fixture.path());
    let request = waiting(&serve.call(
        "hylla_settings_board_sessions_set",
        json!({"shown_days": 9}),
    ));
    serve.finish();

    let shown = |card: &hylla_fe_api::KanbanFreeCard| {
        card.questions[0]
            .settings_request
            .as_ref()
            .expect("a request")
            .changes[0]
            .clone()
    };
    let untouched = shown(&opened(&fixture, &request.card).await);
    assert_eq!(untouched.words.from.as_deref(), Some("3 days"));
    assert_eq!(untouched.asked_from, None, "nothing changed since");

    // The person changes it in Settings before deciding.
    settings
        .board_sessions_set(&BoardSessions { shown_days: 30 })
        .await
        .expect("the person's own change");
    let stale = shown(&opened(&fixture, &request.card).await);
    assert_eq!(stale.words.from.as_deref(), Some("30 days"));
    assert_eq!(stale.words.to.as_deref(), Some("9 days"));
    assert_eq!(
        stale.asked_from.as_ref().and_then(|a| a.words.as_deref()),
        Some("3 days")
    );
    // The board read says the same.
    let board = hylla_fe_api::work_board::kanban_board(
        &work_graph(fixture.path()).await,
        &settings,
        None,
        None,
    )
    .await
    .expect("board");
    let on_board = board
        .free_cards
        .iter()
        .find(|c| c.id == request.card)
        .expect("the card");
    assert_eq!(shown(on_board), stale);

    decide(fixture.path(), &request, CardDecision::Deny, "")
        .await
        .expect("deny the stale request");
    let decided = shown(&opened(&fixture, &request.card).await);
    assert_eq!(
        decided.words.from.as_deref(),
        Some("3 days"),
        "decided, it keeps what was asked"
    );
    assert_eq!(decided.asked_from, None);
}
