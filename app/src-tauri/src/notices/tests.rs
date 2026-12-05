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
        idle: false,
    }
}

/// A terminal's wait at its agent's idle prompt.
fn idle() -> NoticeRequest {
    NoticeRequest {
        idle: true,
        ..request(NoticeKind::Attention)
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

/// [`decide`] for a request no board question covers.
fn route(n: &Notices, r: &NoticeRequest, p: Presence) -> (DesktopRoute, PhoneRoute) {
    decide(n, r, p, false)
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
    assert_eq!(route(&notices(), &looking, AT_DESK).0, DesktopRoute::Seen);
}

#[test]
fn a_focused_window_elsewhere_gets_a_toast_and_an_unfocused_one_a_system_notice() {
    let elsewhere = NoticeRequest {
        window_focused: true,
        ..request(NoticeKind::LongCommand)
    };
    assert_eq!(
        route(&notices(), &elsewhere, AT_DESK).0,
        DesktopRoute::InApp
    );
    // Looking at the tab without window focus is not looking: another app is in front.
    let behind = NoticeRequest {
        looking: true,
        ..request(NoticeKind::LongCommand)
    };
    assert_eq!(route(&notices(), &behind, AT_DESK).0, DesktopRoute::System);
}

/// Any Hylla build outside a lane's test prefix puts a notice in front of the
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
        Err(PostError::Failed("the post failed".to_owned()))
    });
    if cfg!(feature = "wdio") {
        assert_eq!((posted, shown), (0, Ok(())));
    } else {
        assert_eq!(posted, 1, "the real app posts its notice");
        assert_eq!(
            shown,
            Err(PostError::Failed("the post failed".to_owned())),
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
    let r = request(NoticeKind::LongCommand);
    assert_eq!(route(&notices(), &r, AT_DESK).1, PhoneRoute::DesktopInUse);
    assert_eq!(route(&notices(), &r, AWAY).1, PhoneRoute::Sent);
    assert_eq!(route(&notices(), &r, ON_PHONE).1, PhoneRoute::Sent);
}

/// A terminal that waits on the person reaches them: the macOS banner unless
/// they are looking at it, and the phone too, even at the desk. Their own off
/// switches still win, and every other kind keeps its routes.
#[test]
fn a_blocking_terminal_wait_reaches_banner_and_phone_unless_looking_at_it() {
    let wait = request(NoticeKind::Attention);
    let focused = NoticeRequest {
        window_focused: true,
        ..wait.clone()
    };
    let looking = NoticeRequest {
        looking: true,
        ..focused.clone()
    };
    let long_focused = NoticeRequest {
        window_focused: true,
        ..request(NoticeKind::LongCommand)
    };
    let question = NoticeRequest {
        target: NoticeTarget::Question {
            question_id: "hylla.work@main/question/q1".into(),
        },
        window_focused: true,
        ..request(NoticeKind::Question)
    };
    let attention_elsewhere = NoticeRequest {
        target: NoticeTarget::Question {
            question_id: "hylla.work@main/question/q1".into(),
        },
        ..focused.clone()
    };
    let mut desktop_off = notices();
    desktop_off.desktop.attention = false;
    let cases = [
        (
            "an attention notice for no terminal, focused, not looking",
            notices(),
            attention_elsewhere,
            (DesktopRoute::InApp, PhoneRoute::DesktopInUse),
        ),
        (
            "focused, not looking, at the desk",
            notices(),
            focused.clone(),
            (DesktopRoute::System, PhoneRoute::Sent),
        ),
        (
            "an idle prompt, focused, not looking",
            notices(),
            NoticeRequest {
                idle: true,
                ..focused.clone()
            },
            (DesktopRoute::System, PhoneRoute::Sent),
        ),
        (
            "looking at it",
            notices(),
            looking,
            (DesktopRoute::Seen, PhoneRoute::DesktopInUse),
        ),
        (
            "unfocused",
            notices(),
            wait,
            (DesktopRoute::System, PhoneRoute::Sent),
        ),
        (
            "a long command, focused elsewhere",
            notices(),
            long_focused,
            (DesktopRoute::InApp, PhoneRoute::DesktopInUse),
        ),
        (
            "a board question",
            notices(),
            question,
            (DesktopRoute::InApp, PhoneRoute::ByBoard),
        ),
        (
            "the desktop switched off",
            desktop_off,
            focused,
            (DesktopRoute::Off, PhoneRoute::Sent),
        ),
    ];
    for (label, n, r, expect) in cases {
        assert_eq!(route(&n, &r, AT_DESK), expect, "{label}");
    }
}

#[test]
fn each_device_measures_a_long_command_against_its_own_declared_time() {
    let mut r = request(NoticeKind::LongCommand);
    r.duration_ms = Some(29_999);
    assert_eq!(
        route(&notices(), &r, AWAY),
        (DesktopRoute::Short, PhoneRoute::Short)
    );
    r.duration_ms = Some(30_000);
    assert_eq!(
        route(&notices(), &r, AWAY),
        (DesktopRoute::System, PhoneRoute::Short)
    );
    r.duration_ms = Some(60_000);
    assert_eq!(
        route(&notices(), &r, AWAY),
        (DesktopRoute::System, PhoneRoute::Sent)
    );
}

#[test]
fn a_kind_turned_off_on_one_device_stays_on_the_other() {
    let mut n = notices();
    n.desktop.attention = false;
    let r = request(NoticeKind::Attention);
    assert_eq!(route(&n, &r, AWAY), (DesktopRoute::Off, PhoneRoute::Sent));
    let mut n = notices();
    n.phone.attention = false;
    assert_eq!(route(&n, &r, AWAY), (DesktopRoute::System, PhoneRoute::Off));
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
        route(&notices(), &q, AWAY),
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
        "windowFocused": true, "looking": false, "private": false, "idle": false
    }))
    .expect("parses");
    // A webview that does not say whether the wait is idle is refused, never
    // read as one way or the other.
    assert!(serde_json::from_value::<NoticeRequest>(serde_json::json!({
        "kind": "attention", "title": "t", "body": "b", "durationMs": null,
        "target": {"kind": "terminal", "tabId": 1, "leafId": 2, "session": 9},
        "windowFocused": true, "looking": false, "private": false
    }))
    .is_err());
    assert_eq!(
        serde_json::to_value(PhoneRoute::Covered).unwrap(),
        serde_json::json!("covered")
    );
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
            desktop: DesktopRoute::System,
            desktop_error: Some(PostError::TimedOut),
            phone: PhoneRoute::DesktopInUse,
            phone_error: None,
            board_unchecked: true,
        })
        .unwrap(),
        serde_json::json!({"desktop": "system",
                           "desktopError": {"kind": "timed_out",
                                            "message": PostError::TimedOut.to_string()},
                           "phone": "desktop_in_use", "phoneError": null,
                           "boardUnchecked": true})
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
    db.seed_question_link(DataFlavor::Stable)
        .await
        .expect("link");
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
        ["hylla://terminal?id=42&pid=4242"]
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

#[cfg(unix)]
mod apple_push {
    //! Apple push from the desktop app, observed on the wire: a loopback HTTPS + HTTP/2 server
    //! stands in for Apple's, and everything on this side of it is the real sender, the real
    //! settings store and a real signing key. A script stands in for the person's login shell.
    //! The lookup itself (`hylla_config::login_shell`) is proven where it lives; these prove the
    //! app sends with it.

    use std::path::{Path, PathBuf};

    use hylla_config::EnvThenLoginShell;
    use hylla_mcp::notify::apns::{ApnsEndpoints, ApnsSender};
    use hylla_test_support::apns_server::{self, CA_PEM, SIGNING_KEY_P8};

    use super::*;

    const TOKEN: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

    /// Three variable names no other test declares, so nextest's one process per test is the
    /// only thing that ever sets them.
    struct Names {
        team: String,
        kid: String,
        key: String,
    }

    impl Names {
        fn new(tag: &str) -> Self {
            let names = Self {
                team: format!("NOTICE_{tag}_TEAM"),
                kid: format!("NOTICE_{tag}_KID"),
                key: format!("NOTICE_{tag}_KEY"),
            };
            for name in [&names.team, &names.kid, &names.key] {
                assert!(std::env::var_os(name).is_none(), "{name} must start unset");
            }
            names
        }
    }

    /// A stand-in for the person's login shell, written into `dir`. It records the arguments it
    /// was started with, one per line, in `shell-ran`; exports `exports` as their startup files
    /// would; then runs the command it was given with `/bin/sh`. macOS has already started it
    /// once, recording nothing, so the shell read's own bound times the read, not the OS's check
    /// of a new file.
    fn fake_login_shell(dir: &Path, exports: &[(&str, &str)]) -> (String, PathBuf) {
        use hylla_test_support::warm_up::{admit, ADMIT_ARG, SCRIPT_ADMIT_LINE};
        use std::os::unix::fs::PermissionsExt as _;
        let ran = dir.join("shell-ran");
        let mut script = format!(
            "#!/bin/sh\n{SCRIPT_ADMIT_LINE}printf '%s\\n' \"$@\" > '{}'\n",
            ran.display()
        );
        for (name, value) in exports {
            script.push_str(&format!("export {name}='{value}'\n"));
        }
        script.push_str("while [ \"$#\" -gt 0 ] && [ \"$1\" != -c ]; do shift; done\n");
        script.push_str("exec /bin/sh \"$@\"\n");
        let path = dir.join("fake-login-shell");
        std::fs::write(&path, script).expect("write the shell");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        // The second shell of a test reuses the path; only a run of this one may leave the mark.
        let _ = std::fs::remove_file(&ran);
        admit(&path, &[ADMIT_ARG]);
        assert!(
            !ran.exists(),
            "the warm-up start was recorded as a shell run"
        );
        (path.to_str().expect("utf-8").to_owned(), ran)
    }

    /// The notify row declaring Apple push with `names`, one phone registered, and the tap
    /// link seeded, in a real settings store.
    async fn store(names: &Names) -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.setting_set(
            hylla_config::NOTIFY_ROW,
            &serde_json::json!({"enabled": true, "kind": "apns", "apns_topic": "io.hylla.mobile",
                                "apns_team_id_env_var": names.team, "apns_key_id_env_var": names.kid,
                                "apns_key_path_env_var": names.key,
                                "timeout_ms": 5000, "connect_timeout_ms": 5000}),
        )
        .await
        .expect("notify row");
        db.seed_question_link(DataFlavor::Stable)
            .await
            .expect("link");
        db.apns_device_set(
            "phone-1",
            TOKEN,
            hylla_settings::ApnsEnvironment::Sandbox,
            Some(OTHER_TOPIC),
        )
        .await
        .expect("register");
        db
    }

    /// A bundle id the phone registered under that is not the declared topic, the TestFlight
    /// build's.
    const OTHER_TOPIC: &str = "io.hylla.mobile.test";

    fn sender_to(base: &str, vars: EnvThenLoginShell) -> ApnsSender {
        let base = reqwest::Url::parse(base).expect("a URL");
        desktop_sender(
            ApnsEndpoints::trusting(base.clone(), base, CA_PEM).expect("roots"),
            vars,
        )
    }

    /// A terminal notice reaches every phone registered in the app's settings store, through
    /// Apple's HTTP/2 interface, with this app's own environment holding the credentials.
    #[tokio::test]
    async fn a_phone_notice_is_sent_to_the_phones_registered_in_the_apps_settings_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key_path = dir.path().join("AuthKey_TEST.p8");
        std::fs::write(&key_path, SIGNING_KEY_P8).expect("key");
        let names = Names::new("PUSH");
        let (shell, ran) = fake_login_shell(dir.path(), &[]);
        std::env::set_var(&names.team, "TEAMID1234");
        std::env::set_var(&names.kid, "KEYID56789");
        std::env::set_var(&names.key, &key_path);
        let db = store(&names).await;
        let (base, log) = apns_server::spawn_apns(apns_server::accept_all());

        let pushed = push_to_phone_via(
            &sender_to(&base, EnvThenLoginShell::shell(shell)),
            &db,
            &request(NoticeKind::Attention),
            |_| None,
        )
        .await;

        assert_eq!(pushed, (PhoneRoute::Sent, None));
        let seen = log.lock().expect("log").clone();
        assert_eq!(seen.len(), 1, "one push, to the one registered phone");
        assert_eq!(
            (
                seen[0].method.as_str(),
                seen[0].path.clone(),
                seen[0].version.as_str()
            ),
            ("POST", format!("/3/device/{TOKEN}"), "HTTP/2.0")
        );
        assert_eq!(
            seen[0].header("apns-topic"),
            Some(OTHER_TOPIC),
            "the phone's own topic, not the declared one"
        );
        let payload: serde_json::Value = serde_json::from_slice(&seen[0].body).expect("json");
        assert_eq!(
            payload,
            serde_json::json!({"aps": {"alert": {"title": "Hylla", "body": "A terminal needs you"}}})
        );
        assert!(
            !ran.exists(),
            "the app's own environment answered; no shell started"
        );
    }

    /// The same notice from an app opened from Finder or the Dock: none of the variables are in
    /// its environment, and the push still goes, with what a new terminal holds.
    #[tokio::test]
    async fn an_app_without_the_variables_pushes_with_a_new_terminals() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key_path = dir.path().join("AuthKey_TEST.p8");
        std::fs::write(&key_path, SIGNING_KEY_P8).expect("key");
        let names = Names::new("FINDER");
        let key = key_path.to_str().expect("utf-8");
        let (shell, ran) = fake_login_shell(
            dir.path(),
            &[
                (&names.team, "TEAMID1234"),
                (&names.kid, "KEYID56789"),
                (&names.key, key),
            ],
        );
        let db = store(&names).await;
        let (base, log) = apns_server::spawn_apns(apns_server::accept_all());

        let pushed = push_to_phone_via(
            &sender_to(&base, EnvThenLoginShell::shell(shell)),
            &db,
            &request(NoticeKind::Attention),
            |_| None,
        )
        .await;

        assert_eq!(pushed, (PhoneRoute::Sent, None));
        assert_eq!(log.lock().expect("log").len(), 1);
        assert!(ran.exists(), "the terminal's environment was read");

        // And with the key path in neither place, the notice fails naming it, sending nothing.
        let names = Names::new("FINDER_NO_KEY");
        let (shell, _) = fake_login_shell(
            dir.path(),
            &[(&names.team, "TEAMID1234"), (&names.kid, "KEYID56789")],
        );
        let db = store(&names).await;
        let (base, log) = apns_server::spawn_apns(apns_server::accept_all());
        let (route, error) = push_to_phone_via(
            &sender_to(&base, EnvThenLoginShell::shell(shell)),
            &db,
            &request(NoticeKind::Attention),
            |_| None,
        )
        .await;
        assert_eq!(route, PhoneRoute::Failed);
        let error = error.expect("a failure says why");
        assert!(error.contains(&format!("`{}`", names.key)), "{error}");
        assert!(
            !error.contains("KEYID56789") && !error.contains("TEAMID1234"),
            "{error}"
        );
        assert!(log.lock().expect("log").is_empty(), "nothing was sent");
    }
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

/// Runs [`deliver`] with `presence`, counting the system notices it shows,
/// against a `work.db` holding no question.
async fn deliver_counting(
    db: &SettingsDb,
    r: &NoticeRequest,
    presence: Presence,
) -> (Result<NoticeOutcome, String>, usize) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    deliver_against(db, &work, r, presence).await
}

/// The real `work.db` the app reads, in a fresh data directory under `dir`.
async fn open_work(dir: &tempfile::TempDir) -> WorkGraph {
    std::fs::create_dir_all(dir.path().join("data")).expect("data dir");
    crate::hylla::test_runner_work(dir.path()).await
}

/// The name terminal `id`'s shell is started with, read off the real command
/// the app spawns it by: what that shell's `hylla serve` stamps on a question.
fn shell_name(id: u32) -> String {
    crate::modules::pty::exported_terminal_name(id).expect("the shell is named")
}

/// [`deliver_counting`] against `work`, naming terminals as the app does.
async fn deliver_against(
    db: &SettingsDb,
    work: &WorkGraph,
    r: &NoticeRequest,
    presence: Presence,
) -> (Result<NoticeOutcome, String>, usize) {
    let mut shown = 0;
    let outcome = deliver(
        db,
        work,
        r,
        |_| presence,
        |_| {
            shown += 1;
            std::future::ready(Ok(()))
        },
        |_| Some(4242),
        crate::modules::pty::ids::identity,
    )
    .await;
    (outcome, shown)
}

/// A system notice macOS would not show, as [`deliver`]'s `show` answers.
fn refused(why: PostError) -> std::future::Ready<Result<(), PostError>> {
    std::future::ready(Err(why))
}

/// One case of [`post_verdict`]: its name, what macOS said, the person's
/// answer when they are asked, and the verdict.
type VerdictCase = (
    &'static str,
    Result<Authorization, PostError>,
    Option<Result<bool, PostError>>,
    Result<(), PostError>,
);

/// What macOS says about Hylla's notices decides whether a post is made, and
/// the person is asked only when they never were.
#[test]
fn post_verdict_posts_only_what_macos_lets_show() {
    let refuses = || Err::<(), _>(PostError::Refused);
    let failed = |why: &str| PostError::Failed(why.to_owned());
    let cases: [VerdictCase; 8] = [
        ("allowed", Ok(Authorization::from_raw(2)), None, Ok(())),
        ("provisional", Ok(Authorization::from_raw(3)), None, Ok(())),
        ("ephemeral", Ok(Authorization::from_raw(4)), None, Ok(())),
        ("denied", Ok(Authorization::from_raw(1)), None, refuses()),
        (
            "never asked, then allowed",
            Ok(Authorization::from_raw(0)),
            Some(Ok(true)),
            Ok(()),
        ),
        (
            "never asked, then refused",
            Ok(Authorization::from_raw(0)),
            Some(Ok(false)),
            refuses(),
        ),
        (
            "never asked, and the ask failed",
            Ok(Authorization::from_raw(0)),
            Some(Err(failed("no answer"))),
            Err(failed("no answer")),
        ),
        (
            "no notification center",
            Err(PostError::NoCentre),
            None,
            Err(PostError::NoCentre),
        ),
    ];
    for (label, status, ask, expect) in cases {
        let mut asked = 0;
        let got = post_verdict(status, || {
            asked += 1;
            ask.clone().unwrap_or(Ok(true))
        });
        assert_eq!(got, expect, "{label}");
        assert_eq!(asked, usize::from(ask.is_some()), "{label}: asked");
    }
    assert_eq!(
        post_verdict(Ok(Authorization::from_raw(9)), || Ok(false)),
        Ok(()),
        "a status this build does not know still posts"
    );
}

/// The idle prompt is the one wait a board question can already have told the
/// person about; every other wait still reaches the phone, and the desktop's
/// route never changes.
#[test]
fn only_an_idle_prompt_a_board_question_covers_skips_the_phone() {
    let n = notices();
    assert_eq!(
        decide(&n, &idle(), AWAY, true),
        (DesktopRoute::System, PhoneRoute::Covered)
    );
    assert_eq!(
        decide(&n, &idle(), AWAY, false),
        (DesktopRoute::System, PhoneRoute::Sent)
    );
    assert_eq!(
        decide(&n, &request(NoticeKind::Attention), AWAY, true),
        (DesktopRoute::System, PhoneRoute::Sent),
        "a permission prompt is a new ask the question did not cover"
    );
    let looking_idle = NoticeRequest {
        window_focused: true,
        looking: true,
        ..idle()
    };
    assert_eq!(
        decide(&n, &looking_idle, AT_DESK, true),
        (DesktopRoute::Seen, PhoneRoute::DesktopInUse)
    );
    assert_eq!(
        decide(&n, &idle(), AT_DESK, true),
        (DesktopRoute::System, PhoneRoute::Covered),
        "a covered idle prompt is not pushed again, even at the desk"
    );
    let private_idle = NoticeRequest {
        idle: true,
        ..private(NoticeKind::Attention)
    };
    assert_eq!(decide(&n, &private_idle, AWAY, true).1, PhoneRoute::Private);
}

#[test]
fn only_a_terminals_wait_can_be_an_idle_prompt() {
    assert_eq!(check(&idle()), Ok(()));
    let long = NoticeRequest {
        idle: true,
        ..request(NoticeKind::LongCommand)
    };
    assert_eq!(check(&long), Err(NoticeRefusal::StrayIdle));
    let question = NoticeRequest {
        idle: true,
        target: NoticeTarget::Question {
            question_id: "q".into(),
        },
        ..request(NoticeKind::Attention)
    };
    assert_eq!(check(&question), Err(NoticeRefusal::StrayIdle));
}

/// Asks a question on a fresh card from terminal `terminal`, as `hylla serve`
/// in that terminal writes it; returns the card and the question.
async fn ask_from(
    work: &WorkGraph,
    key: &str,
    terminal: Option<String>,
) -> (hylla_work::WorkNode, hylla_work::WorkNode) {
    let author = || hylla_work::Author::new("orchestrator").expect("author");
    let card = work
        .create_card(
            hylla_work::NewCard {
                key: key.to_owned(),
                author: author(),
                title: format!("card {key}"),
                column: "todo".to_owned(),
                body: String::new(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    let cascade = crate::hylla::test_cascade(std::path::Path::new("/"));
    let question = work
        .ask(
            &card.id,
            hylla_work::NewQuestion {
                key: format!("q-{key}"),
                author: author(),
                title: "Which one?".to_owned(),
                body: "Pick one.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal,
            },
            &hylla_work::WorkLimits::resolve(&cascade).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    (card, question)
}

/// Records that `question`'s push reached the phone, as `hylla serve` does
/// once its sink accepts it.
async fn pushed(work: &WorkGraph, question: &hylla_work::WorkNode) {
    work.record_receipt(
        &question.id,
        &hylla_work::Author::new(hylla_work::DEVELOPER).expect("person"),
        hylla_work::ReceiptStage::Pushed,
    )
    .await
    .expect("record the push");
}

/// End to end on a real `work.db` and the declared sink: terminal 42's idle
/// prompt reaches the phone until a question from it was pushed, and again
/// once that question is answered or its card archived. Its permission prompt,
/// and terminal 43's idle prompt, always do. A question whose push was turned
/// off or refused writes no push record, so it reads as never pushed here.
#[tokio::test]
async fn an_idle_prompt_is_pushed_unless_a_pushed_open_question_from_its_terminal_covers_it() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    let pushes = || log.lock().expect("log").len();
    let session = |id: u32, r: NoticeRequest| NoticeRequest {
        target: NoticeTarget::Terminal {
            tab_id: 3,
            leaf_id: 7,
            session: Some(id),
        },
        ..r
    };

    let (_, elsewhere) = ask_from(&work, "elsewhere", None).await;
    pushed(&work, &elsewhere).await;
    let (outcome, _) = deliver_against(&db, &work, &session(42, idle()), AWAY).await;
    assert_eq!(outcome.expect("idle").phone, PhoneRoute::Sent);
    assert_eq!(pushes(), 1, "a question from no terminal covers none");

    let (card, asked) = ask_from(&work, "here", Some(shell_name(42))).await;
    let (outcome, _) = deliver_against(&db, &work, &session(42, idle()), AWAY).await;
    let outcome = outcome.expect("not pushed");
    assert_eq!(outcome.phone, PhoneRoute::Sent);
    assert!(!outcome.board_unchecked, "the board was read: {outcome:?}");
    assert_eq!(
        pushes(),
        2,
        "a question nobody was told about covered the wait"
    );

    pushed(&work, &asked).await;
    let (outcome, shown) = deliver_against(&db, &work, &session(42, idle()), AWAY).await;
    let outcome = outcome.expect("covered");
    assert_eq!(
        (outcome.desktop, outcome.phone),
        (DesktopRoute::System, PhoneRoute::Covered)
    );
    assert_eq!(shown, 1, "the desktop notice is unchanged");
    assert_eq!(pushes(), 2, "a covered idle prompt reached the phone");

    let permission = session(42, request(NoticeKind::Attention));
    let (outcome, _) = deliver_against(&db, &work, &permission, AWAY).await;
    assert_eq!(outcome.expect("permission").phone, PhoneRoute::Sent);
    assert_eq!(pushes(), 3);

    let (outcome, _) = deliver_against(&db, &work, &session(43, idle()), AWAY).await;
    assert_eq!(outcome.expect("other terminal").phone, PhoneRoute::Sent);
    assert_eq!(pushes(), 4);

    let person = || hylla_work::Author::new(hylla_work::DEVELOPER).expect("person");
    let archived = work.archive_card(&card, person()).await.expect("archive");
    let (outcome, _) = deliver_against(&db, &work, &session(42, idle()), AWAY).await;
    assert_eq!(outcome.expect("archived").phone, PhoneRoute::Sent);
    assert_eq!(
        pushes(),
        5,
        "a question on an archived card covered the wait"
    );
    work.unarchive_card(&archived, person())
        .await
        .expect("unarchive");
    let (outcome, _) = deliver_against(&db, &work, &session(42, idle()), AWAY).await;
    assert_eq!(outcome.expect("back").phone, PhoneRoute::Covered);
    assert_eq!(pushes(), 5);

    work.answer(
        &asked,
        hylla_work::Author::new(hylla_work::DEVELOPER).expect("person"),
        "this one",
    )
    .await
    .expect("answer");
    let (outcome, _) = deliver_against(&db, &work, &session(42, idle()), AWAY).await;
    assert_eq!(outcome.expect("answered").phone, PhoneRoute::Sent);
    assert_eq!(pushes(), 6);
}

/// A terminal that cannot be named leaves it unknown whether the person
/// already heard. Telling them twice beats telling them nothing: the wait is
/// pushed, and the outcome says the board went unchecked, with the technical
/// reason kept for the log rather than the person.
#[tokio::test]
async fn an_idle_prompt_whose_terminal_cannot_be_named_is_pushed_and_says_so() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    let outcome = deliver(
        &db,
        &work,
        &idle(),
        |_| AWAY,
        |_| std::future::ready(Ok(())),
        |_| Some(4242),
        |_| Err("terminal names: the id file was never installed".to_owned()),
    )
    .await
    .expect("delivered");
    assert_eq!(outcome.phone, PhoneRoute::Sent, "{outcome:?}");
    assert_eq!(outcome.phone_error, None, "{outcome:?}");
    assert!(outcome.board_unchecked, "{outcome:?}");
    assert_eq!(log.lock().expect("log").len(), 1, "the wait was not pushed");
}

/// The system notice is shown for exactly the System route: never for a toast,
/// for what the person already sees, or for a kind turned off.
#[tokio::test]
async fn only_the_system_route_shows_a_system_notice() {
    let (base, _log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;

    let unfocused = request(NoticeKind::Attention);
    let (outcome, shown) = deliver_counting(&db, &unfocused, AT_DESK).await;
    let outcome = outcome.expect("sent");
    assert_eq!(
        (outcome.desktop, outcome.desktop_error),
        (DesktopRoute::System, None)
    );
    assert_eq!(shown, 1);

    for (label, r) in [
        (
            "focused elsewhere",
            NoticeRequest {
                window_focused: true,
                ..request(NoticeKind::LongCommand)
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

/// A desktop notice that would not show never silences the phone: the push
/// still goes, and the outcome carries the desktop's failure.
#[tokio::test]
async fn a_desktop_notice_that_fails_still_reaches_the_phone() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    let outcome = deliver(
        &db,
        &work,
        &request(NoticeKind::Attention),
        |_| AWAY,
        |_| {
            refused(PostError::Failed(
                "Notification Center refused it".to_owned(),
            ))
        },
        |_| Some(4242),
        crate::modules::pty::ids::identity,
    )
    .await
    .expect("a failed desktop notice still delivers to the phone");
    assert_eq!(
        (outcome.desktop, outcome.phone),
        (DesktopRoute::System, PhoneRoute::Sent),
        "{outcome:?}"
    );
    assert_eq!(
        outcome.desktop_error,
        Some(PostError::Failed(
            "Notification Center refused it".to_owned()
        )),
        "the desktop's failure is reported"
    );
    assert_eq!(outcome.phone_error, None, "{outcome:?}");
    assert_eq!(log.lock().expect("log").len(), 1, "the phone heard nothing");

    // Both failing: each failure is carried, neither hides the other.
    let (base, _log) = spawn_recording_fixture_server(500, Vec::new());
    let db = settings_declared(&base).await;
    let outcome = deliver(
        &db,
        &work,
        &request(NoticeKind::Attention),
        |_| AWAY,
        |_| {
            refused(PostError::Failed(
                "Notification Center refused it".to_owned(),
            ))
        },
        |_| Some(4242),
        crate::modules::pty::ids::identity,
    )
    .await
    .expect("both failures are an outcome, not a refusal");
    assert_eq!(outcome.phone, PhoneRoute::Failed, "{outcome:?}");
    assert!(
        outcome.desktop_error.is_some() && outcome.phone_error.is_some(),
        "{outcome:?}"
    );
}

/// A banner macOS refuses, or one still waiting on the person's answer to
/// macOS's ask, is never the end of it: a notice the phone was not due,
/// because the person is at the desk, is pushed to the phone instead.
#[tokio::test]
async fn a_post_macos_refuses_or_still_asks_about_is_heard_on_the_phone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    let cases = [
        ("refused", PostError::Refused),
        ("asking", PostError::Asking),
    ];
    for (kind, why) in cases {
        let (base, log) = spawn_recording_fixture_server(200, Vec::new());
        let db = settings_declared(&base).await;
        let outcome = deliver(
            &db,
            &work,
            &request(NoticeKind::LongCommand),
            |_| AT_DESK,
            |_| refused(why.clone()),
            |_| Some(4242),
            crate::modules::pty::ids::identity,
        )
        .await
        .expect(kind);
        assert_eq!(
            (outcome.desktop, outcome.phone),
            (DesktopRoute::System, PhoneRoute::Sent),
            "{kind}: {outcome:?}"
        );
        // The webview tells a standing reason from one failed post by `kind`.
        assert_eq!(
            serde_json::to_value(&outcome).expect("outcome")["desktopError"],
            serde_json::json!({"kind": kind, "message": why.to_string()}),
            "{kind}: {outcome:?}"
        );
        assert_eq!(
            log.lock().expect("log").len(),
            1,
            "{kind}: the phone heard nothing"
        );
    }
}

/// macOS asks the person once: a post that comes while the ask is out waits
/// on that same answer, and a post whose bound runs out before the person
/// answers fails as still asking.
#[test]
fn posts_during_one_ask_share_its_answer_and_one_past_its_bound_is_asking() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let ask = OneAsk::default();
    let starts = Arc::new(AtomicUsize::new(0));
    let (keep, kept) = std::sync::mpsc::channel::<AskAnswer>();
    let counting = |starts: Arc<AtomicUsize>, keep: std::sync::mpsc::Sender<AskAnswer>| {
        move |answer: AskAnswer| {
            starts.fetch_add(1, Ordering::SeqCst);
            keep.send(answer).expect("the test holds the answer");
        }
    };
    let short = std::time::Duration::from_millis(10);
    let fresh = std::time::Duration::from_secs(3600);
    assert_eq!(
        ask.answer(counting(starts.clone(), keep.clone()), short, fresh),
        Err(PostError::Asking),
        "the first post's bound ran out before the person answered"
    );
    let second = std::thread::spawn({
        let (ask, starts, keep) = (ask.clone(), starts.clone(), keep.clone());
        move || {
            ask.answer(
                counting(starts, keep),
                std::time::Duration::from_secs(20),
                fresh,
            )
        }
    });
    while ask.waiting() == 0 {
        std::thread::yield_now();
    }
    kept.recv().expect("the first post asked")(Ok(true));
    assert_eq!(second.join().expect("the second post"), Ok(true));
    assert_eq!(starts.load(Ordering::SeqCst), 1, "macOS was asked twice");
    assert_eq!(
        ask.answer(counting(starts.clone(), keep), short, fresh),
        Err(PostError::Asking),
        "a post after the answer waits on a new ask"
    );
    assert_eq!(
        starts.load(Ordering::SeqCst),
        2,
        "a post after the answer did not ask"
    );
}

/// An ask macOS never answers holds later posts only until it is stale;
/// then the next post asks again.
#[test]
fn an_unanswered_ask_is_given_up_once_stale() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let short = std::time::Duration::from_millis(10);
    let cases = [
        ("a fresh ask", std::time::Duration::from_secs(3600), 1),
        ("a stale ask", std::time::Duration::ZERO, 2),
    ];
    for (label, stale, asks) in cases {
        let ask = OneAsk::default();
        let starts = AtomicUsize::new(0);
        let (keep, _kept) = std::sync::mpsc::channel::<AskAnswer>();
        for _ in 0..2 {
            let start = |answer: AskAnswer| {
                starts.fetch_add(1, Ordering::SeqCst);
                keep.send(answer).expect("the test holds the answer");
            };
            assert_eq!(
                ask.answer(start, short, stale),
                Err(PostError::Asking),
                "{label}"
            );
        }
        assert_eq!(starts.load(Ordering::SeqCst), asks, "{label}: asks made");
    }
}

/// A poster never waits without end on a notice the main thread took: past
/// its wait the post is reported as timed out.
#[test]
fn a_handed_notice_is_waited_for_within_a_bound() {
    use std::time::Duration;
    let wait = Duration::from_millis(20);
    let bound = Duration::from_secs(2);
    let cases = [
        ("shown in time", true, true, Ok(())),
        ("never taken", false, false, Err(PostError::TimedOut)),
        ("taken, late", true, false, Err(PostError::TimedOut)),
    ];
    for (label, taken, answered, expect) in cases {
        let handover = Handover::default();
        let (done, handed) = std::sync::mpsc::channel();
        if taken {
            assert!(handover.clone().take(), "{label}");
        }
        if answered {
            done.send(Ok(())).expect("the test holds the receiver");
        }
        let started = std::time::Instant::now();
        assert_eq!(handed_answer(&handed, &handover, wait), expect, "{label}");
        assert!(started.elapsed() < bound, "{label}: waited past its bound");
        // The sender lived through the call, so the bounded wait ended it.
        drop(done);
    }
}

/// A failed post pushes instead only where the desk alone held the phone
/// back: the person's own choices still win, and a run with no notification
/// center, which shows nothing ever, pushes nothing in its place.
#[tokio::test]
async fn a_failed_post_pushes_instead_only_where_the_desk_held_the_phone_back() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    let (_, asked) = ask_from(&work, "covering", Some(shell_name(42))).await;
    pushed(&work, &asked).await;
    let mut phone_off = notices();
    phone_off.phone.attention = false;
    let refuses = PostError::Refused;
    let cases = [
        (
            "the phone's choice is off",
            phone_off,
            request(NoticeKind::Attention),
            refuses.clone(),
            PhoneRoute::Off,
        ),
        (
            "a private tab",
            notices(),
            private(NoticeKind::LongCommand),
            refuses.clone(),
            PhoneRoute::Private,
        ),
        (
            "a board question covered the wait",
            notices(),
            idle(),
            refuses,
            PhoneRoute::Covered,
        ),
        (
            "no notification center",
            notices(),
            request(NoticeKind::LongCommand),
            PostError::NoCentre,
            PhoneRoute::DesktopInUse,
        ),
    ];
    for (label, n, r, why, expect) in cases {
        let db = settings_with_sink(&base, true).await;
        db.notices_set(&n).await.expect("notices row");
        let outcome = deliver(
            &db,
            &work,
            &r,
            |_| AT_DESK,
            |_| refused(why),
            |_| Some(4242),
            crate::modules::pty::ids::identity,
        )
        .await
        .expect(label);
        assert_eq!(
            (outcome.desktop, outcome.phone),
            (DesktopRoute::System, expect),
            "{label}: {outcome:?}"
        );
        assert!(outcome.desktop_error.is_some(), "{label}: {outcome:?}");
        assert!(
            log.lock().expect("log").is_empty(),
            "{label}: the phone was pushed"
        );
    }
}

/// A phone that is due never waits behind the desktop's post: its push is
/// made while the post still waits on macOS.
#[tokio::test]
async fn a_due_phone_is_pushed_while_the_desktop_post_still_waits() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_work(&dir).await;
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let pushes = log.clone();
    let wait = request(NoticeKind::Attention);
    let delivering = deliver(
        &db,
        &work,
        &wait,
        |_| AWAY,
        |_| async move {
            // macOS's answer comes only once the phone has been pushed.
            released.await.expect("released");
            Ok(())
        },
        |_| Some(4242),
        crate::modules::pty::ids::identity,
    );
    let watching = async move {
        while pushes.lock().expect("log").is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        release.send(()).expect("the post waits");
    };
    let (outcome, ()) = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        futures_util::future::join(delivering, watching),
    )
    .await
    .expect("the phone waited behind the desktop post");
    let outcome = outcome.expect("delivered");
    assert_eq!(
        (outcome.desktop, outcome.desktop_error, outcome.phone),
        (DesktopRoute::System, None, PhoneRoute::Sent)
    );
}

/// The main thread and a poster whose wait ran out race for a notice; only
/// one wins, so a notice reported as not shown never shows late.
#[test]
fn a_handed_notice_is_shown_or_cancelled_never_both() {
    let cases: [(&str, bool, (bool, bool)); 2] = [
        ("the main thread takes it first", true, (true, false)),
        ("the poster cancels it first", false, (false, true)),
    ];
    for (label, main_first, expect) in cases {
        let handover = Handover::default();
        let main = handover.clone();
        let got = if main_first {
            let taken = main.take();
            (taken, handover.cancel())
        } else {
            let cancelled = handover.cancel();
            (main.take(), cancelled)
        };
        assert_eq!(got, expect, "{label}: (taken, cancelled)");
    }
}

/// The webview tells a standing refusal from a failed post by `kind`, and
/// shows `message`.
#[test]
fn a_failed_post_tells_the_webview_its_kind_and_words() {
    let cases = [
        (PostError::NoCentre, "no_centre"),
        (PostError::Refused, "refused"),
        (PostError::TimedOut, "timed_out"),
        (PostError::Asking, "asking"),
        (PostError::Failed("it broke".to_owned()), "failed"),
    ];
    for (error, kind) in cases {
        assert_eq!(
            serde_json::to_value(&error).expect("serializes"),
            serde_json::json!({ "kind": kind, "message": error.to_string() }),
            "{kind}"
        );
    }
    assert_eq!(
        PostError::Failed("it broke".to_owned()).to_string(),
        "it broke"
    );
}

/// The phone push happens only when the route says so, and a missing row
/// refuses before anything is shown or sent.
#[tokio::test]
async fn the_phone_is_pushed_only_on_its_route_and_a_missing_row_sends_nothing() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let db = settings_declared(&base).await;
    let r = request(NoticeKind::LongCommand);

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
