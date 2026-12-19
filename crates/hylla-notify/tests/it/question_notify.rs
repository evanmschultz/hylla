//! The question push, observed on the wire against loopback fixture servers.

use std::time::{Duration, Instant};

use hylla_config::{Cascade, Layer, NotifyConfig, resolve_notify_config};
use hylla_notify::apns::ApnsSender;
use hylla_notify::{
    NotifyError, NotifyReceipt, QuestionSummary, SinkReceipt, notify_question, question_url,
};
use hylla_test_support::fixture_server::{spawn_recording_fixture_server, spawn_silent_server};

// Every declaration here is ntfy only, so the Apple push sender each call is
// handed is never reached.
const TOPIC: &str = "/hylla-q";

fn config(base: &str, extra: &str, timeout_ms: u64) -> NotifyConfig {
    let toml = format!(
        "[notify]\nenabled = true\nkind = \"ntfy\"\nurl = \"{base}{TOPIC}\"\n\
         timeout_ms = {timeout_ms}\nconnect_timeout_ms = {timeout_ms}\n{extra}"
    );
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(&toml).expect("valid toml"));
    resolve_notify_config(&cascade).expect("declaration resolves")
}

fn question() -> QuestionSummary {
    QuestionSummary::new(
        "Ship the phone link över Tailscale?",
        Some("https://board.example/cards/42".parse().unwrap()),
    )
    .unwrap()
}

#[tokio::test]
async fn posts_the_title_as_body_with_ntfy_headers_and_no_token() {
    let (base, log) = spawn_recording_fixture_server(200, br#"{"id":"x"}"#.to_vec());

    let receipt = notify_question(
        &ApnsSender::apple(),
        &config(&base, "", 5_000),
        None,
        &question(),
    )
    .await
    .expect("sent");

    assert_eq!(
        receipt,
        NotifyReceipt::Sent {
            sinks: vec![SinkReceipt::Ntfy { status: 200 }]
        }
    );
    let seen = log.lock().unwrap();
    assert_eq!(seen.len(), 1, "exactly one request");
    let req = &seen[0];
    assert!(
        req.request_line.starts_with(&format!("POST {TOPIC} ")),
        "{}",
        req.request_line
    );
    assert_eq!(
        String::from_utf8(req.body.clone()).unwrap(),
        "Ship the phone link över Tailscale?"
    );
    assert_eq!(req.header_values("title"), ["Hylla has a question"]);
    assert_eq!(
        req.header_values("click"),
        ["https://board.example/cards/42"]
    );
    assert_eq!(
        req.header_values("content-type"),
        ["text/plain; charset=utf-8"]
    );
    assert!(req.header_values("authorization").is_empty());
}

#[tokio::test]
async fn no_link_sends_no_click_header() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let q = QuestionSummary::new("Merge lane i3a?", None).unwrap();

    notify_question(&ApnsSender::apple(), &config(&base, "", 5_000), None, &q)
        .await
        .expect("sent");

    assert!(log.lock().unwrap()[0].header_values("click").is_empty());
}

#[tokio::test]
async fn the_bearer_token_is_read_from_the_named_env_var() {
    const VAR: &str = "NOTIFY_TEST_TOKEN_READ";
    // SAFETY: nextest runs each test in its own process, and no other test
    // in this binary names this variable.
    unsafe { std::env::set_var(VAR, "tk_fixturetoken") };
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());

    notify_question(
        &ApnsSender::apple(),
        &config(&base, &format!("token_env_var = \"{VAR}\"\n"), 5_000),
        None,
        &question(),
    )
    .await
    .expect("sent");

    assert_eq!(
        log.lock().unwrap()[0].header_values("authorization"),
        ["Bearer tk_fixturetoken"]
    );
}

#[tokio::test]
async fn a_non_ascii_ntfy_token_is_refused_without_echoing_it() {
    const VAR: &str = "NOTIFY_TEST_NON_ASCII";
    const TOKEN: &str = "fixture-über";
    // SAFETY: nextest isolates this test, and no other test uses this variable.
    unsafe { std::env::set_var(VAR, TOKEN) };
    let sink = config(
        "http://127.0.0.1:0",
        &format!("token_env_var = \"{VAR}\"\n"),
        5_000,
    );
    let err = notify_question(&ApnsSender::apple(), &sink, None, &question())
        .await
        .expect_err("invalid bearer header");
    assert!(matches!(err, NotifyError::Header { what: "token" }));
    assert!(!err.to_string().contains(TOKEN));
}

#[tokio::test]
async fn an_unset_token_var_is_loud_and_sends_nothing() {
    const VAR: &str = "NOTIFY_TEST_TOKEN_UNSET";
    // SAFETY: as above.
    unsafe { std::env::remove_var(VAR) };
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());

    let err = notify_question(
        &ApnsSender::apple(),
        &config(&base, &format!("token_env_var = \"{VAR}\"\n"), 5_000),
        None,
        &question(),
    )
    .await
    .unwrap_err();

    assert!(matches!(err, NotifyError::Token(_)), "{err}");
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_hung_sink_fires_the_declared_timeout_and_escalates() {
    let base = spawn_silent_server();
    let started = Instant::now();

    // The outer bound only proves the call ended by itself; the declared
    // 300 ms is what must end it.
    let err = tokio::time::timeout(
        Duration::from_secs(10),
        notify_question(
            &ApnsSender::apple(),
            &config(&base, "", 300),
            None,
            &question(),
        ),
    )
    .await
    .expect("the notifier bounded itself")
    .unwrap_err();

    let elapsed = started.elapsed();
    assert!(
        matches!(
            err,
            NotifyError::Timeout {
                timeout_ms: 300,
                connect_timeout_ms: 300
            }
        ),
        "{err}"
    );
    assert!(elapsed >= Duration::from_millis(300), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    assert!(
        !err.to_string().contains(&base),
        "the URL is never rendered"
    );
}

#[tokio::test]
async fn a_non_2xx_answer_is_a_loud_rejection() {
    let (base, log) = spawn_recording_fixture_server(403, br#"{"error":"forbidden"}"#.to_vec());

    let err = notify_question(
        &ApnsSender::apple(),
        &config(&base, "", 5_000),
        None,
        &question(),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(err, NotifyError::Rejected { status: 403 }),
        "{err}"
    );
    assert!(!err.to_string().contains(&base));
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn disabled_makes_no_request() {
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let mut cascade = Cascade::new();
    cascade.push(
        Layer::defaults(&format!(
            "[notify]\nenabled = false\nkind = \"ntfy\"\nurl = \"{base}{TOPIC}\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n"
        ))
        .unwrap(),
    );
    let config = resolve_notify_config(&cascade).unwrap();

    let receipt = notify_question(&ApnsSender::apple(), &config, None, &question())
        .await
        .unwrap();

    assert_eq!(receipt, NotifyReceipt::Disabled);
    assert!(log.lock().unwrap().is_empty());
}

/// The stable root's link reads back to the same question under the stable
/// scheme, and reaches the wire as the Click header.
#[tokio::test]
async fn the_stable_link_round_trips_and_rides_the_click_header() {
    use hylla_config::DataFlavor;
    use hylla_settings::shipped_question_link;

    let id = "hylla-work@main/question/9f1c a&b=c";
    let link = shipped_question_link(DataFlavor::Stable).expect("a stable link");
    let url = question_url(&link, id).unwrap();
    assert_eq!(url.scheme(), "hylla");
    assert_eq!(url.host_str(), Some("question"));
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    assert_eq!(pairs, [("id".to_owned(), id.to_owned())]);

    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    let q = QuestionSummary::new("Merge lane i3a?", Some(url.clone())).unwrap();
    notify_question(&ApnsSender::apple(), &config(&base, "", 5_000), None, &q)
        .await
        .expect("sent");
    assert_eq!(
        log.lock().unwrap()[0].header_values("click"),
        [url.as_str()]
    );
}

/// A terminal notice rides the same sink under its own fixed heading, and its
/// tap target names the desktop session and the shell it runs, under this
/// build's scheme.
#[tokio::test]
async fn a_terminal_notice_carries_its_heading_and_session_link() {
    use hylla_config::DataFlavor;
    use hylla_notify::{NotifyHeading, notify_push_via, terminal_url};
    use hylla_settings::shipped_question_link;

    let link = shipped_question_link(DataFlavor::Stable).expect("a stable link");
    let url = terminal_url(&link, 42, 81234).unwrap();
    assert_eq!(url.as_str(), "hylla://terminal?id=42&pid=81234");

    for (heading, title) in [
        (NotifyHeading::Attention, "A terminal needs you"),
        (NotifyHeading::LongCommand, "A command finished"),
    ] {
        let (base, log) = spawn_recording_fixture_server(200, Vec::new());
        let push = QuestionSummary::new("cargo test · 3 min", Some(url.clone())).unwrap();
        let receipt = notify_push_via(
            &ApnsSender::apple(),
            &config(&base, "", 5_000),
            None,
            heading,
            &push,
        )
        .await
        .expect("sent");
        assert_eq!(
            receipt,
            NotifyReceipt::Sent {
                sinks: vec![SinkReceipt::Ntfy { status: 200 }]
            }
        );
        let seen = log.lock().unwrap();
        assert_eq!(seen[0].header_values("title"), [title]);
        assert_eq!(seen[0].header_values("click"), [url.as_str()]);
        assert_eq!(
            String::from_utf8(seen[0].body.clone()).unwrap(),
            "cargo test · 3 min"
        );
    }
}

#[test]
fn a_blank_or_multi_line_title_is_refused_before_any_send() {
    assert!(matches!(
        QuestionSummary::new("   ", None),
        Err(NotifyError::EmptyTitle)
    ));
    assert!(matches!(
        QuestionSummary::new("Title\nthe full explanation", None),
        Err(NotifyError::MultiLineTitle)
    ));
}

#[test]
fn enabled_with_no_url_is_a_config_error() {
    let mut cascade = Cascade::new();
    cascade.push(
        Layer::defaults(
            "[notify]\nenabled = true\nkind = \"ntfy\"\ntimeout_ms = 1\nconnect_timeout_ms = 1\n",
        )
        .unwrap(),
    );
    assert!(matches!(
        resolve_notify_config(&cascade),
        Err(hylla_config::ConfigError::MissingKey(k)) if k == "notify.url"
    ));
}
