use std::num::NonZeroU64;

use hylla_config::DataFlavor;
use hylla_settings::{shipped_notices, DeviceNotices, NoticeKind, Notices, SettingsDb};
use hylla_test_support::fixture_server::spawn_recording_fixture_server;

use super::*;

fn ms(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).expect("nonzero")
}

/// Thresholds apart, so a test can land between them.
fn notices() -> Notices {
    let shipped = shipped_notices().expect("seed parses");
    Notices {
        desktop: DeviceNotices {
            long_command_ms: ms(30_000),
            ..shipped.desktop
        },
        phone: DeviceNotices {
            long_command_ms: ms(60_000),
            ..shipped.phone
        },
        ..shipped
    }
}

fn terminal() -> NoticeTarget {
    NoticeTarget::Terminal {
        tab_id: 3,
        leaf_id: 7,
        session: Some(42),
    }
}

fn request(kind: NoticeKind) -> NoticeRequest {
    NoticeRequest {
        kind,
        title: "Claude needs your input".into(),
        body: "api tab".into(),
        duration_ms: (kind == NoticeKind::LongCommand).then_some(90_000),
        target: terminal(),
        window_focused: false,
        looking: false,
        private: false,
    }
}

/// A private tab's request as the webview builds it: the fixed words only.
fn private(kind: NoticeKind) -> NoticeRequest {
    NoticeRequest {
        title: private_title(kind)
            .expect("the shared words parse")
            .expect("a terminal kind")
            .into(),
        body: String::new(),
        private: true,
        ..request(kind)
    }
}

const AT_DESK: Presence = Presence {
    away: false,
    phone_live: false,
};
const AWAY: Presence = Presence {
    away: true,
    phone_live: false,
};
const ON_PHONE: Presence = Presence {
    away: false,
    phone_live: true,
};

#[test]
fn what_the_person_looks_at_in_the_focused_window_gets_no_notice_but_is_listed() {
    let looking = NoticeRequest {
        window_focused: true,
        looking: true,
        ..request(NoticeKind::Attention)
    };
    assert_eq!(decide(&notices(), &looking, AT_DESK).0, DesktopRoute::Seen);
}

#[test]
fn a_focused_window_elsewhere_gets_a_toast_and_an_unfocused_one_a_system_notice() {
    let elsewhere = NoticeRequest {
        window_focused: true,
        ..request(NoticeKind::Attention)
    };
    assert_eq!(
        decide(&notices(), &elsewhere, AT_DESK).0,
        DesktopRoute::InApp
    );
    // Looking at the tab without window focus is not looking: another app is in front.
    let behind = NoticeRequest {
        looking: true,
        ..request(NoticeKind::Attention)
    };
    assert_eq!(decide(&notices(), &behind, AT_DESK).0, DesktopRoute::System);
}

/// The real app and the developer's dev build put a notice in front of the
/// person; a lane's test build, driven behind their work, never does.
#[test]
fn only_a_lane_test_build_runs_unseen() {
    // A build with the WebDriver in it is driven unseen whatever it is named.
    let driven = cfg!(feature = "wdio");
    for shown in ["app.hylla", "app.hylla.dev", "app.hylla.testing"] {
        assert_eq!(runs_unseen(shown), driven, "{shown}");
    }
    for unseen in ["app.hylla.test.boardcard", "app.hylla.test.x"] {
        assert!(runs_unseen(unseen), "{unseen} runs unseen");
    }
}

const TEST_BUILD: &str = "app.hylla.test.boardcard";
const REAL_APP: &str = "app.hylla";

/// A test build never hands macOS a notice; the real app does, unless the
/// build carries the WebDriver and so runs unseen whatever its name.
#[test]
fn a_test_build_posts_no_system_notice() {
    let mut posted = 0;
    let shown = post_unless_unseen(TEST_BUILD, || {
        posted += 1;
        Ok(())
    });
    assert_eq!(shown, Ok(()), "a test build's notice is not an error");
    assert_eq!(posted, 0, "a test build posted a system notice");

    let mut posted = 0;
    let shown = post_unless_unseen(REAL_APP, || {
        posted += 1;
        Err("the post failed".to_owned())
    });
    if cfg!(feature = "wdio") {
        assert_eq!((posted, shown), (0, Ok(())));
    } else {
        assert_eq!(posted, 1, "the real app posts its notice");
        assert_eq!(
            shown,
            Err("the post failed".to_owned()),
            "a failed post is not hidden"
        );
    }
}

/// A click on a notice tells a test build's webview what to open, and never
/// brings its window over the developer's work.
#[test]
fn a_notice_click_never_raises_a_test_builds_window() {
    let (mut raised, mut told) = (0, 0);
    answer_click(
        TEST_BUILD,
        || {
            raised += 1;
            Ok(())
        },
        || {
            told += 1;
            Ok(())
        },
    );
    assert_eq!(raised, 0, "a click raised a test build's window");
    assert_eq!(told, 1, "the webview still hears what the click was for");

    let (mut raised, mut told) = (0, 0);
    answer_click(
        REAL_APP,
        || {
            raised += 1;
            Err("no window".to_owned())
        },
        || {
            told += 1;
            Ok(())
        },
    );
    let expect_raised = usize::from(!cfg!(feature = "wdio"));
    assert_eq!(
        raised, expect_raised,
        "the real app comes forward on a click"
    );
    assert_eq!(
        told, 1,
        "a window that would not come forward still hears the click"
    );
}

/// At launch a test build clears every notice an earlier build left, since a
/// click on one makes macOS bring the test build forward; the real app keeps
/// its own.
#[test]
fn a_test_build_clears_earlier_notices_at_launch() {
    let mut cleared = 0;
    assert!(clear_earlier_if_unseen(TEST_BUILD, || cleared += 1));
    assert_eq!(cleared, 1, "a test build left earlier notices in place");

    let mut cleared = 0;
    let said = clear_earlier_if_unseen(REAL_APP, || cleared += 1);
    let expect = cfg!(feature = "wdio");
    assert_eq!(said, expect);
    assert_eq!(
        cleared,
        usize::from(expect),
        "the real app cleared the person's notices"
    );
}

#[test]
fn the_phone_hears_only_when_the_desktop_is_not_in_use_or_a_phone_is_on_the_link() {
    let r = request(NoticeKind::Attention);
    assert_eq!(decide(&notices(), &r, AT_DESK).1, PhoneRoute::DesktopInUse);
    assert_eq!(decide(&notices(), &r, AWAY).1, PhoneRoute::Sent);
    assert_eq!(decide(&notices(), &r, ON_PHONE).1, PhoneRoute::Sent);
}

#[test]
fn each_device_measures_a_long_command_against_its_own_declared_time() {
    let mut r = request(NoticeKind::LongCommand);
    r.duration_ms = Some(29_999);
    assert_eq!(
        decide(&notices(), &r, AWAY),
        (DesktopRoute::Short, PhoneRoute::Short)
    );
    r.duration_ms = Some(30_000);
    assert_eq!(
        decide(&notices(), &r, AWAY),
        (DesktopRoute::System, PhoneRoute::Short)
    );
    r.duration_ms = Some(60_000);
    assert_eq!(
        decide(&notices(), &r, AWAY),
        (DesktopRoute::System, PhoneRoute::Sent)
    );
}

#[test]
fn a_kind_turned_off_on_one_device_stays_on_the_other() {
    let mut n = notices();
    n.desktop.attention = false;
    let r = request(NoticeKind::Attention);
    assert_eq!(decide(&n, &r, AWAY), (DesktopRoute::Off, PhoneRoute::Sent));
    let mut n = notices();
    n.phone.attention = false;
    assert_eq!(
        decide(&n, &r, AWAY),
        (DesktopRoute::System, PhoneRoute::Off)
    );
}

/// `hylla serve` pushes a question when it is asked; a second push from the
/// desktop would reach the phone twice.
#[test]
fn a_board_question_reaches_the_desktop_and_is_never_pushed_twice() {
    let q = NoticeRequest {
        target: NoticeTarget::Question {
            question_id: "hylla.work@main/question/q1".into(),
        },
        ..request(NoticeKind::Question)
    };
    assert_eq!(
        decide(&notices(), &q, AWAY),
        (DesktopRoute::System, PhoneRoute::ByBoard)
    );
}

#[test]
fn a_request_no_route_could_send_faithfully_is_refused() {
    let mut r = request(NoticeKind::Attention);
    r.title = "  ".into();
    assert_eq!(check(&r), Err(NoticeRefusal::EmptyTitle));
    let mut r = request(NoticeKind::Attention);
    r.body = "one\ntwo".into();
    assert_eq!(check(&r), Err(NoticeRefusal::MultiLine { field: "body" }));
    let mut r = request(NoticeKind::LongCommand);
    r.duration_ms = None;
    assert_eq!(check(&r), Err(NoticeRefusal::NoDuration));
    let mut r = request(NoticeKind::Attention);
    r.duration_ms = Some(1);
    assert_eq!(check(&r), Err(NoticeRefusal::StrayDuration));
    assert_eq!(check(&request(NoticeKind::LongCommand)), Ok(()));
}

/// The webview's wire shape: a rename on either side silently breaks it.
#[test]
fn the_request_and_outcome_wire_shapes_are_what_the_webview_speaks() {
    let r: NoticeRequest = serde_json::from_value(serde_json::json!({
        "kind": "long_command", "title": "t", "body": "b", "durationMs": 5,
        "target": {"kind": "terminal", "tabId": 1, "leafId": 2, "session": 9},
        "windowFocused": true, "looking": false, "private": false
    }))
    .expect("parses");
    assert_eq!(
        r.target,
        NoticeTarget::Terminal {
            tab_id: 1,
            leaf_id: 2,
            session: Some(9)
        }
    );
    assert_eq!(
        serde_json::to_value(NoticeTarget::Question {
            question_id: "q".into()
        })
        .unwrap(),
        serde_json::json!({"kind": "question", "questionId": "q"})
    );
    assert_eq!(
        serde_json::to_value(NoticeOutcome {
            desktop: DesktopRoute::InApp,
            phone: PhoneRoute::DesktopInUse,
            phone_error: None
        })
        .unwrap(),
        serde_json::json!({"desktop": "in_app", "phone": "desktop_in_use", "phoneError": null})
    );
}

async fn settings_with_sink(base: &str, enabled: bool) -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    db.setting_set(
        hylla_config::NOTIFY_ROW,
        &serde_json::json!({"enabled": enabled, "kind": "ntfy", "url": format!("{base}/notices"),
                            "timeout_ms": 5000, "connect_timeout_ms": 5000}),
    )
    .await
    .expect("notify row");
    db.seed_question_link(DataFlavor::Dev).await.expect("link");
    db
}

/// The phone path observed on the wire: the declared sink gets one POST with
/// the kind's fixed heading, the one-line text, and a tap target naming the
/// desktop session.
#[tokio::test]
async fn a_phone_notice_posts_to_the_declared_sink_with_a_link_to_its_terminal() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_with_sink(&base, true).await;

    let pushed = push_to_phone(&db, &request(NoticeKind::Attention), |session| {
        (session == 42).then_some(4242)
    })
    .await;

    assert_eq!(pushed, (PhoneRoute::Sent, None));
    let seen = log.lock().expect("log");
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].request_line.starts_with("POST /notices "),
        "{}",
        seen[0].request_line
    );
    assert_eq!(seen[0].header_values("title"), ["A terminal needs you"]);
    assert_eq!(
        seen[0].header_values("click"),
        ["hylla-dev://terminal?id=42&pid=4242"]
    );
    assert_eq!(
        String::from_utf8(seen[0].body.clone()).expect("utf8"),
        "Claude needs your input · api tab"
    );
}

/// A session the phone cannot mirror (closed, or not shared) still gets its
/// push, with no tap target that would open nothing or the wrong shell.
#[tokio::test]
async fn a_session_with_no_shell_found_is_pushed_with_no_tap_target() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_with_sink(&base, true).await;

    let pushed = push_to_phone(&db, &request(NoticeKind::Attention), |_| None).await;

    assert_eq!(pushed, (PhoneRoute::Sent, None));
    let seen = log.lock().expect("log");
    assert_eq!(seen.len(), 1);
    assert!(seen[0].header_values("click").is_empty());
}

#[tokio::test]
async fn a_sink_declared_off_sends_nothing_and_a_refusing_one_is_a_loud_failure() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_with_sink(&base, false).await;
    assert_eq!(
        push_to_phone(&db, &request(NoticeKind::LongCommand), |_| Some(1)).await,
        (PhoneRoute::SinkOff, None)
    );
    assert!(log.lock().expect("log").is_empty());

    let (base, _log) = spawn_recording_fixture_server(500, Vec::new());
    let db = settings_with_sink(&base, true).await;
    let (route, error) = push_to_phone(&db, &request(NoticeKind::LongCommand), |_| Some(1)).await;
    assert_eq!(route, PhoneRoute::Failed);
    assert!(
        error.as_deref().is_some_and(|e| e.contains("HTTP 500")),
        "{error:?}"
    );
}

/// A terminal notice is sent to every phone registered in the app's settings
/// store: the store is handed to Apple push, which reads the phones' tokens
/// from it. The stand-in for Apple's host never answers, so the failure names
/// the phone the store held; without the store it would name no phone.
#[tokio::test]
async fn a_phone_notice_is_sent_to_the_phones_registered_in_the_apps_settings_store() {
    use hylla_mcp::notify::apns::{ApnsEndpoints, ApnsSender};
    use hylla_test_support::apns_tls;
    use hylla_test_support::fixture_server::spawn_silent_server;

    const TOKEN: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";
    let dir = tempfile::tempdir().expect("tempdir");
    let key_path = dir.path().join("AuthKey_TEST.p8");
    std::fs::write(&key_path, apns_tls::SIGNING_KEY_P8).expect("key");
    let (team, kid, key) = (
        "NOTICE_PUSH_TEST_TEAM",
        "NOTICE_PUSH_TEST_KID",
        "NOTICE_PUSH_TEST_KEY",
    );
    // Set before the send spawns any thread; nextest gives each test its own
    // process, and only this test names these variables.
    std::env::set_var(team, "TEAMID1234");
    std::env::set_var(kid, "KEYID56789");
    std::env::set_var(key, &key_path);
    let db = SettingsDb::open_in_memory().await.expect("settings");
    db.setting_set(
        hylla_config::NOTIFY_ROW,
        &serde_json::json!({"enabled": true, "kind": "apns", "apns_topic": "io.hylla.mobile",
                            "apns_team_id_env_var": team, "apns_key_id_env_var": kid,
                            "apns_key_path_env_var": key,
                            "timeout_ms": 300, "connect_timeout_ms": 300}),
    )
    .await
    .expect("notify row");
    db.seed_question_link(DataFlavor::Dev).await.expect("link");
    db.apns_device_set("phone-1", TOKEN, hylla_settings::ApnsEnvironment::Sandbox)
        .await
        .expect("register");
    let silent = reqwest::Url::parse(&spawn_silent_server().replacen("http://", "https://", 1))
        .expect("a URL");
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(silent.clone(), silent, apns_tls::CA_PEM).expect("roots"),
    );

    let (route, error) = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        push_to_phone_via(&sender, &db, &request(NoticeKind::Attention), |_| None),
    )
    .await
    .expect("the sender bounded itself");

    assert_eq!(route, PhoneRoute::Failed);
    let error = error.expect("a failure says why");
    assert!(
        error.starts_with("Apple push failed for 1 of 1 phones: phone phone-1: ")
            && error.contains("did not answer in time"),
        "{error}"
    );
}

/// Either a locked screen or enough idle time is away; neither alone is needed.
#[test]
fn a_locked_screen_is_away_at_once_and_so_is_enough_idle_time() {
    let away = |locked, idle| Presence::read(locked, idle, 600_000, 0).away;
    assert!(away(true, 0), "locked with fresh input");
    assert!(away(false, 600_000), "unlocked at the declared idle time");
    assert!(!away(false, 599_999), "unlocked, just under it");
    assert!(away(true, 600_000));
}

#[test]
fn a_phone_on_the_link_is_live_and_none_is_not() {
    assert!(Presence::read(false, 0, 600_000, 1).phone_live);
    assert!(Presence::read(false, 0, 600_000, 2).phone_live);
    assert!(!Presence::read(false, 0, 600_000, 0).phone_live);
}

async fn settings_declared(base: &str) -> SettingsDb {
    let db = settings_with_sink(base, true).await;
    db.notices_set(&notices()).await.expect("notices row");
    db
}

/// Runs [`deliver`] with `presence`, counting the system notices it shows.
async fn deliver_counting(
    db: &SettingsDb,
    r: &NoticeRequest,
    presence: Presence,
) -> (Result<NoticeOutcome, String>, usize) {
    let mut shown = 0;
    let outcome = deliver(
        db,
        r,
        |_| presence,
        |_| {
            shown += 1;
            Ok(())
        },
        |_| Some(4242),
    )
    .await;
    (outcome, shown)
}

/// The system notice is shown for exactly the System route: never for a toast,
/// for what the person already sees, or for a kind turned off.
#[tokio::test]
async fn only_the_system_route_shows_a_system_notice() {
    let (base, _log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;

    let unfocused = request(NoticeKind::Attention);
    let (outcome, shown) = deliver_counting(&db, &unfocused, AT_DESK).await;
    assert_eq!(outcome.expect("sent").desktop, DesktopRoute::System);
    assert_eq!(shown, 1);

    for (label, r) in [
        (
            "focused elsewhere",
            NoticeRequest {
                window_focused: true,
                ..request(NoticeKind::Attention)
            },
        ),
        (
            "looking",
            NoticeRequest {
                window_focused: true,
                looking: true,
                ..request(NoticeKind::Attention)
            },
        ),
    ] {
        let (outcome, shown) = deliver_counting(&db, &r, AT_DESK).await;
        assert_ne!(
            outcome.expect(label).desktop,
            DesktopRoute::System,
            "{label}"
        );
        assert_eq!(shown, 0, "{label}");
    }
}

/// The phone push happens only when the route says so, and a missing row
/// refuses before anything is shown or sent.
#[tokio::test]
async fn the_phone_is_pushed_only_on_its_route_and_a_missing_row_sends_nothing() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let r = request(NoticeKind::Attention);

    let (outcome, _) = deliver_counting(&db, &r, AT_DESK).await;
    assert_eq!(outcome.expect("at desk").phone, PhoneRoute::DesktopInUse);
    assert!(log.lock().expect("log").is_empty());

    let (outcome, _) = deliver_counting(&db, &r, AWAY).await;
    assert_eq!(outcome.expect("away").phone, PhoneRoute::Sent);
    assert_eq!(log.lock().expect("log").len(), 1);

    assert!(db
        .setting_delete(hylla_settings::NOTICES_KEY)
        .await
        .expect("remove"));
    let (outcome, shown) = deliver_counting(&db, &r, AWAY).await;
    assert_eq!(outcome, Err(NoticeRefusal::Missing.to_string()));
    assert_eq!(shown, 0);
    assert_eq!(log.lock().expect("log").len(), 1);
}

/// A private tab never reaches the phone, even away with a phone on the link,
/// and its notice carries only the fixed words for its kind.
#[tokio::test]
async fn a_private_tab_never_reaches_the_phone_and_names_no_command() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let everywhere = Presence {
        away: true,
        phone_live: true,
    };
    for kind in [NoticeKind::Attention, NoticeKind::LongCommand] {
        let (outcome, shown) = deliver_counting(&db, &private(kind), everywhere).await;
        let outcome = outcome.expect("private notice");
        assert_eq!(
            (outcome.desktop, outcome.phone),
            (DesktopRoute::System, PhoneRoute::Private),
            "{kind:?}"
        );
        assert_eq!(shown, 1, "{kind:?}");
    }
    assert!(log.lock().expect("log").is_empty());

    let named = NoticeRequest {
        title: "ssh finished".into(),
        ..private(NoticeKind::LongCommand)
    };
    assert_eq!(check(&named), Err(NoticeRefusal::PrivateText));
    let with_body = NoticeRequest {
        body: "3 min · private".into(),
        ..private(NoticeKind::LongCommand)
    };
    assert_eq!(check(&with_body), Err(NoticeRefusal::PrivateText));
    let question = NoticeRequest {
        private: true,
        duration_ms: None,
        ..request(NoticeKind::Question)
    };
    assert_eq!(check(&question), Err(NoticeRefusal::PrivateQuestion));
}

/// The words come from the file the webview sends from, one line each, and a
/// board question has none.
#[test]
fn the_private_words_are_the_shared_file_and_one_line_each() {
    let file: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src/modules/notices/private-words.json"
    ))
    .expect("the shared file parses");
    for (kind, key) in [
        (NoticeKind::Attention, "attention"),
        (NoticeKind::LongCommand, "long_command"),
    ] {
        let words = private_title(kind)
            .expect("parses")
            .expect("a terminal kind");
        assert_eq!(Some(words), file[key].as_str(), "{key}");
        assert!(
            !words.trim().is_empty() && !words.contains(['\n', '\r']),
            "{key}"
        );
        assert_eq!(check(&private(kind)), Ok(()), "{key}");
    }
    assert_eq!(private_title(NoticeKind::Question), Ok(None));
}

/// A click with no target says why: a notice from an earlier launch, or one
/// this launch let go past the cap.
#[test]
fn a_click_with_no_target_names_the_right_reason() {
    let launch = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60";
    let earlier = "7c1d0e22-9a4b-4f10-8e2d-3b5a6c7d8e9f";
    assert_eq!(
        why_no_target(&notice_id(launch), launch),
        LostReason::TooOld
    );
    assert_eq!(
        why_no_target(&notice_id(earlier), launch),
        LostReason::EarlierLaunch
    );
    // An identifier from before launches were named in it.
    let bare = uuid::Uuid::new_v4().to_string();
    assert_eq!(why_no_target(&bare, launch), LostReason::EarlierLaunch);
    assert_eq!(
        why_no_target(&format!("{launch}x"), launch),
        LostReason::EarlierLaunch
    );
    // The webview reads the reason by these words.
    assert_eq!(
        serde_json::to_value(LostReason::EarlierLaunch).unwrap(),
        serde_json::json!("earlier_launch")
    );
    assert_eq!(
        serde_json::to_value(LostReason::TooOld).unwrap(),
        serde_json::json!("too_old")
    );
}

/// Every notice this run posts names this run, so a click after a restart is
/// told apart from one this run let go.
#[test]
fn this_runs_notices_carry_its_launch() {
    assert!(notice_id(launch()).starts_with(&format!("{}.", launch())));
    assert_eq!(launch(), launch());
}

fn posted(targets: &mut Targets, id: &str) -> usize {
    targets.insert(id.into(), Some(terminal()))
}

#[test]
fn a_clicked_notice_opens_its_target_once() {
    let mut t = Targets::new(8);
    posted(&mut t, "a");
    posted(&mut t, "b");
    t.insert("plain".into(), None);
    assert_eq!(t.take("a"), Some(Some(terminal())));
    assert_eq!(t.take("a"), None);
    // A notice with nothing to open is still this run's: it is not lost.
    assert_eq!(t.take("plain"), Some(None));
    assert_eq!(t.len(), 1);
}

/// A dismissed notice is forgotten; one macOS has not confirmed yet is kept,
/// since its absence from Notification Center says nothing.
#[test]
fn a_dismissed_notice_is_forgotten_and_an_undelivered_one_kept() {
    let mut t = Targets::new(8);
    for id in ["shown", "dismissed", "in-flight"] {
        posted(&mut t, id);
    }
    t.mark_delivered("shown");
    t.mark_delivered("dismissed");
    let still: std::collections::HashSet<String> = ["shown".to_owned()].into();
    assert_eq!(t.prune(&still), 1);
    assert_eq!(t.take("dismissed"), None);
    assert!(t.take("shown").is_some());
    assert!(t.take("in-flight").is_some());
}

#[test]
fn past_the_cap_the_oldest_goes_and_the_count_is_returned() {
    let mut t = Targets::new(2);
    assert_eq!(posted(&mut t, "1"), 0);
    assert_eq!(posted(&mut t, "2"), 0);
    assert_eq!(posted(&mut t, "3"), 1);
    assert_eq!(t.len(), 2);
    assert_eq!(t.take("1"), None);
    assert!(t.take("3").is_some());
}
