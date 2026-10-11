//! Apple push, observed on the wire: a loopback HTTPS + HTTP/2 server stands in
//! for Apple's at the network boundary, and everything on this side of it is
//! the real sender, the real settings store and a real signing key.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hylla_config::{Cascade, Layer, NotifyConfig, resolve_notify_config};
use hylla_settings::{ApnsEnvironment, SettingsDb};
use hylla_test_support::apns_server::{self, Answer, CA_PEM, Log, SIGNING_KEY_P8, Seen};
use hylla_test_support::fixture_server::{spawn_recording_fixture_server, spawn_silent_server};
use ring::signature::{ECDSA_P256_SHA256_FIXED, KeyPair as _, UnparsedPublicKey};

use super::*;
use crate::notify::{NotifyHeading, NotifyReceipt, QuestionSummary, notify_push_via};

const TOPIC: &str = "io.hylla.mobile";
const TEAM: &str = "TEAMID1234";
const KEY_ID: &str = "KEYID56789";
/// The tap link `question_url` builds for a question, exactly as sent.
const LINK: &str = "hylla-dev://question?id=hylla-work%40main%2Fquestion%2Fcard-e51e4c7a";
const QUESTION_TITLE: &str = "Ship the private plan to Acme?";

const SANDBOX_TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const PRODUCTION_TOKEN: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

/// The shared stand-in, its base parsed for the sender.
fn spawn_apns(answer: Answer) -> (Url, Log) {
    let (base, log) = apns_server::spawn_apns(answer);
    (Url::parse(&base).expect("a base URL"), log)
}

fn accept_all() -> Answer {
    apns_server::accept_all()
}

/// One question notice through `sender`.
async fn ask(
    sender: &ApnsSender,
    declared: &NotifyConfig,
    devices: Option<&SettingsDb>,
) -> Result<NotifyReceipt, NotifyError> {
    notify_push_via(
        sender,
        declared,
        devices,
        NotifyHeading::Question,
        &question(),
    )
    .await
}

/// The payload a request carried, parsed.
fn payload_of(seen: &Seen) -> serde_json::Value {
    serde_json::from_slice(&seen.body).expect("a JSON payload")
}

/// A throwaway P-256 key in Apple's `.p8` form, and its public half.
fn throwaway_key(dir: &Path) -> (PathBuf, Vec<u8>) {
    let rng = SystemRandom::new();
    let pkcs8 =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).expect("a key");
    let public = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
        .expect("the key loads")
        .public_key()
        .as_ref()
        .to_vec();
    let body = base64url(pkcs8.as_ref())
        .replace('-', "+")
        .replace('_', "/");
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).expect("ascii"))
        .collect();
    let path = dir.join("AuthKey_TEST.p8");
    std::fs::write(
        &path,
        format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        ),
    )
    .expect("write the key");
    (path, public)
}

/// The variables one test declares, named after it so no two tests share one.
struct Vars {
    team: String,
    key_id: String,
    key_path: String,
}

impl Vars {
    fn set(tag: &str, key_path: &Path) -> Self {
        let vars = Self {
            team: format!("APNS_TEST_TEAM_{tag}"),
            key_id: format!("APNS_TEST_KID_{tag}"),
            key_path: format!("APNS_TEST_KEY_{tag}"),
        };
        // SAFETY: nextest runs each test in its own process, and each test
        // names its own variables.
        unsafe {
            std::env::set_var(&vars.team, TEAM);
            std::env::set_var(&vars.key_id, KEY_ID);
            std::env::set_var(&vars.key_path, key_path);
        }
        vars
    }

    fn toml(&self, kind: &str, extra: &str) -> String {
        format!(
            "[notify]\nenabled = true\nkind = \"{kind}\"\napns_topic = \"{TOPIC}\"\n\
             apns_team_id_env_var = \"{}\"\napns_key_id_env_var = \"{}\"\n\
             apns_key_path_env_var = \"{}\"\ntimeout_ms = 5000\nconnect_timeout_ms = 5000\n{extra}",
            self.team, self.key_id, self.key_path
        )
    }
}

fn config(toml: &str) -> NotifyConfig {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(toml).expect("valid toml"));
    resolve_notify_config(&cascade).expect("declaration resolves")
}

fn question() -> QuestionSummary {
    QuestionSummary::new(QUESTION_TITLE, Some(Url::parse(LINK).expect("a link"))).expect("a title")
}

async fn phones(entries: &[(&str, &str, ApnsEnvironment)]) -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("open");
    for (id, token, environment) in entries {
        db.apns_device_set(id, token, *environment, None)
            .await
            .expect("register");
    }
    db
}

/// The decoded header and claims, after checking the signature with `public`.
fn verified_claims(jwt: &str, public: &[u8]) -> (serde_json::Value, serde_json::Value) {
    let (signing_input, signature) = jwt.rsplit_once('.').expect("three segments");
    let (header, claims) = signing_input.split_once('.').expect("three segments");
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public)
        .verify(
            signing_input.as_bytes(),
            &base64_decode(signature).expect("base64url signature"),
        )
        .expect("the signature verifies with the key's public half");
    let json = |segment: &str| -> serde_json::Value {
        serde_json::from_slice(&base64_decode(segment).expect("base64url")).expect("json")
    };
    (json(header), json(claims))
}

#[tokio::test]
async fn each_phone_gets_the_fixed_payload_on_its_own_host_under_a_verified_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, public) = throwaway_key(dir.path());
    let vars = Vars::set("ROUTE", &key_path);
    let (production, production_log) = spawn_apns(accept_all());
    let (sandbox, sandbox_log) = spawn_apns(accept_all());
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production, sandbox, CA_PEM).expect("trusted roots"),
    );
    let devices = phones(&[
        ("dev-phone", SANDBOX_TOKEN, ApnsEnvironment::Sandbox),
        (
            "testflight-phone",
            PRODUCTION_TOKEN,
            ApnsEnvironment::Production,
        ),
    ])
    .await;

    let receipt = notify_push_via(
        &sender,
        &config(&vars.toml("apns", "")),
        Some(&devices),
        NotifyHeading::Question,
        &question(),
    )
    .await
    .expect("sent");

    assert_eq!(
        receipt,
        NotifyReceipt::Sent {
            sinks: vec![SinkReceipt::Apns { phones: 2 }]
        }
    );
    for (log, token) in [
        (&sandbox_log, SANDBOX_TOKEN),
        (&production_log, PRODUCTION_TOKEN),
    ] {
        let seen = log.lock().expect("log").clone();
        assert_eq!(seen.len(), 1, "one request per phone, on its own host");
        let request = &seen[0];
        assert_eq!(
            (
                request.method.as_str(),
                request.path.clone(),
                request.version.as_str(),
                request.header("apns-topic"),
                request.header("apns-push-type"),
                request.header("apns-priority"),
                request.header("content-type"),
            ),
            (
                "POST",
                format!("/3/device/{token}"),
                "HTTP/2.0",
                Some(TOPIC),
                Some("alert"),
                Some("10"),
                Some("application/json"),
            )
        );
        assert_eq!(
            payload_of(request),
            serde_json::json!({
                "aps": {"alert": {"title": "Hylla", "body": "A card needs you"}},
                "link": LINK
            })
        );
        let (header, claims) = verified_claims(request.bearer(), &public);
        assert_eq!(header, serde_json::json!({"alg": "ES256", "kid": KEY_ID}));
        assert_eq!(claims["iss"], TEAM);
        let iat = claims["iat"].as_u64().expect("iat in seconds");
        assert!(unix_now().abs_diff(iat) < 60, "iat {iat} is now");
        assert_eq!(claims.as_object().map(serde_json::Map::len), Some(2));
    }
}

/// A development build and a TestFlight build carry different bundle ids, so each phone is sent
/// under the topic its own registration names; a phone registered before it named one is sent
/// under the declared topic.
#[tokio::test]
async fn each_phone_is_sent_under_its_own_topic_and_an_older_one_under_the_declared() {
    const DECLARED: &str = "io.hylla.declared";
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("TOPICS", &key_path);
    let (production, production_log) = spawn_apns(accept_all());
    let (sandbox, sandbox_log) = spawn_apns(accept_all());
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production, sandbox, CA_PEM).expect("trusted roots"),
    );
    let devices = SettingsDb::open_in_memory().await.expect("open");
    let older_token = "ab".repeat(32);
    for (id, token, environment, topic) in [
        (
            "dev-phone",
            SANDBOX_TOKEN,
            ApnsEnvironment::Sandbox,
            Some("io.hylla.mobile.dev"),
        ),
        (
            "testflight-phone",
            PRODUCTION_TOKEN,
            ApnsEnvironment::Production,
            Some("io.hylla.mobile"),
        ),
        (
            "older-phone",
            older_token.as_str(),
            ApnsEnvironment::Production,
            None,
        ),
    ] {
        devices
            .apns_device_set(id, token, environment, topic)
            .await
            .expect("register");
    }

    let receipt = ask(
        &sender,
        &config(&vars.toml("apns", "").replace(TOPIC, DECLARED)),
        Some(&devices),
    )
    .await
    .expect("sent");

    assert_eq!(
        receipt,
        NotifyReceipt::Sent {
            sinks: vec![SinkReceipt::Apns { phones: 3 }]
        }
    );
    let topics = |log: &Log| -> Vec<(String, Option<String>)> {
        let mut seen: Vec<(String, Option<String>)> = log
            .lock()
            .expect("log")
            .iter()
            .map(|s| (s.path.clone(), s.header("apns-topic").map(str::to_owned)))
            .collect();
        seen.sort();
        seen
    };
    assert_eq!(
        (topics(&sandbox_log), topics(&production_log)),
        (
            vec![(
                format!("/3/device/{SANDBOX_TOKEN}"),
                Some("io.hylla.mobile.dev".to_owned())
            )],
            vec![
                (
                    format!("/3/device/{older_token}"),
                    Some(DECLARED.to_owned())
                ),
                (
                    format!("/3/device/{PRODUCTION_TOKEN}"),
                    Some("io.hylla.mobile".to_owned())
                ),
            ]
        )
    );
}

/// A fake login shell in `dir`: it exports `exports` as a person's startup files would, then runs
/// the command it is handed with `/bin/sh`. Records that it ran in `shell-ran`.
#[cfg(unix)]
fn fake_login_shell(dir: &Path, exports: &[(&str, &str)]) -> (String, PathBuf) {
    use std::os::unix::fs::PermissionsExt as _;
    let ran = dir.join("shell-ran");
    let mut script = format!("#!/bin/sh\n: > '{}'\n", ran.display());
    for (name, value) in exports {
        script.push_str(&format!("export {name}='{value}'\n"));
    }
    script.push_str("while [ \"$#\" -gt 0 ] && [ \"$1\" != -c ]; do shift; done\n");
    script.push_str("exec /bin/sh \"$@\"\n");
    let path = dir.join("fake-login-shell");
    std::fs::write(&path, script).expect("write the shell");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    (path.to_str().expect("utf-8").to_owned(), ran)
}

/// `hylla serve` started by an agent harness may lack what the person's terminal exports. The
/// sender serve uses reads a variable missing from its own environment from the login shell
/// `SHELL` names, and one its environment holds wins over the shell's.
#[cfg(unix)]
#[tokio::test]
async fn the_serve_sender_reads_a_missing_variable_from_the_login_shell_and_its_own_wins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, public) = throwaway_key(dir.path());
    let names = Vars {
        team: "APNS_TEST_TEAM_LOGIN".to_owned(),
        key_id: "APNS_TEST_KID_LOGIN".to_owned(),
        key_path: "APNS_TEST_KEY_LOGIN".to_owned(),
    };
    for name in [&names.team, &names.key_id, &names.key_path] {
        assert!(std::env::var_os(name).is_none(), "{name} starts unset");
    }
    let key = key_path.to_str().expect("utf-8");
    let (shell, ran) = fake_login_shell(
        dir.path(),
        &[
            (&names.team, TEAM),
            (&names.key_id, "SHELLKID01"),
            (&names.key_path, key),
        ],
    );
    // SAFETY: nextest runs each test in its own process, and these names are this test's own.
    unsafe {
        std::env::set_var("SHELL", &shell);
        std::env::set_var(&names.key_id, KEY_ID);
    }
    let (production, log) = spawn_apns(accept_all());
    let sender = ApnsSender::reading_login_shell(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;

    ask(&sender, &config(&names.toml("apns", "")), Some(&devices))
        .await
        .expect("sent with the shell's team and key path");

    assert!(ran.exists(), "the login shell was read");
    let seen = log.lock().expect("log").clone();
    assert_eq!(seen.len(), 1);
    let (header, claims) = verified_claims(seen[0].bearer(), &public);
    assert_eq!(
        (header["kid"].as_str(), claims["iss"].as_str()),
        (Some(KEY_ID), Some(TEAM)),
        "this process's key id wins over the shell's; the team came from the shell"
    );

    // SAFETY: as above.
    unsafe { std::env::remove_var(&names.key_path) };
    let (shell, _) = fake_login_shell(dir.path(), &[(&names.team, TEAM)]);
    // SAFETY: as above.
    unsafe { std::env::set_var("SHELL", &shell) };
    let err = ask(&sender, &config(&names.toml("apns", "")), Some(&devices))
        .await
        .expect_err("no key path anywhere");
    assert!(
        matches!(&err, NotifyError::ApnsCredentialAbsent { var, .. } if *var == names.key_path),
        "{err}"
    );
    assert!(!err.to_string().contains(key), "{err}");
    assert_eq!(log.lock().expect("log").len(), 1, "nothing more was sent");
}

#[tokio::test]
async fn a_notice_without_a_link_carries_its_fixed_words_and_no_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("TERMINAL", &key_path);
    let (production, log) = spawn_apns(accept_all());
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;
    let push = QuestionSummary::new("cargo test -p secret-crate · 3 min", None).expect("text");

    notify_push_via(
        &sender,
        &config(&vars.toml("apns", "")),
        Some(&devices),
        NotifyHeading::LongCommand,
        &push,
    )
    .await
    .expect("sent");

    assert_eq!(
        payload_of(&log.lock().expect("log")[0]),
        serde_json::json!({"aps": {"alert": {"title": "Hylla", "body": "A command finished"}}})
    );
}

#[tokio::test]
async fn one_provider_token_serves_every_send_until_apple_calls_it_expired() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, public) = throwaway_key(dir.path());
    let vars = Vars::set("REUSE", &key_path);
    let path = format!("/3/device/{PRODUCTION_TOKEN}");
    let expired_on_third = path.clone();
    let (production, log) = spawn_apns(Arc::new(move |p: &str, nth: usize| {
        if p == expired_on_third && nth == 3 {
            (403, r#"{"reason":"ExpiredProviderToken"}"#)
        } else {
            (200, "")
        }
    }));
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;
    let declared = config(&vars.toml("apns", ""));

    ask(&sender, &declared, Some(&devices))
        .await
        .expect("first");
    ask(&sender, &declared, Some(&devices))
        .await
        .expect("second");
    let third = ask(&sender, &declared, Some(&devices))
        .await
        .expect_err("Apple calls the token expired");
    ask(&sender, &declared, Some(&devices))
        .await
        .expect("fourth");

    let bearers: Vec<String> = log
        .lock()
        .expect("log")
        .iter()
        .map(|s| s.bearer().to_owned())
        .collect();
    for bearer in &bearers {
        verified_claims(bearer, &public);
    }
    assert!(
        matches!(
            &third,
            NotifyError::Phones { failures, .. }
                if matches!(failures[0].error, NotifyError::ApnsRejected {
                    status: 403,
                    reason: ApnsReason::ExpiredProviderToken
                }) && !failures[0].token_dropped
        ),
        "{third}"
    );
    assert_eq!(
        (
            bearers.len(),
            bearers[0] == bearers[1],
            bearers[1] == bearers[2],
            bearers[2] == bearers[3],
        ),
        (4, true, true, false),
        "reused, reused, then minted afresh after ExpiredProviderToken"
    );
    assert_eq!(devices.apns_devices().await.expect("read").len(), 1);
}

#[test]
fn the_held_token_is_reused_inside_the_refresh_age_and_reminted_at_it() {
    const { assert!(TOKEN_REFRESH_SECS >= 20 * 60 && TOKEN_REFRESH_SECS < 60 * 60) };
    let cache = TokenCache::default();
    let credentials = Credentials {
        team_id: TEAM.to_owned(),
        key_id: KEY_ID.to_owned(),
        key_path: "/k".to_owned(),
    };
    let minted = std::cell::RefCell::new(Vec::new());
    let mint = |now: u64| {
        minted.borrow_mut().push(now);
        Ok(format!("jwt-{now}"))
    };
    let t0 = 1_800_000_000;

    let first = cache.bearer(&credentials, t0, mint).expect("mint");
    let inside = cache
        .bearer(&credentials, t0 + TOKEN_REFRESH_SECS - 1, mint)
        .expect("reuse");
    let at_age = cache
        .bearer(&credentials, t0 + TOKEN_REFRESH_SECS, mint)
        .expect("remint");
    let other_key = Credentials {
        key_id: "OTHERKEY01".to_owned(),
        ..credentials.clone()
    };
    let switched = cache
        .bearer(&other_key, t0 + TOKEN_REFRESH_SECS + 1, mint)
        .expect("remint for the new key");

    assert_eq!(
        (first, inside, at_age, switched, minted.borrow().clone()),
        (
            format!("jwt-{t0}"),
            format!("jwt-{t0}"),
            format!("jwt-{}", t0 + TOKEN_REFRESH_SECS),
            format!("jwt-{}", t0 + TOKEN_REFRESH_SECS + 1),
            vec![t0, t0 + TOKEN_REFRESH_SECS, t0 + TOKEN_REFRESH_SECS + 1],
        )
    );
}

#[tokio::test]
async fn apple_refusals_are_typed_and_only_a_dead_token_is_forgotten() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("REFUSE", &key_path);
    let token = |n: u8| format!("{n:02x}").repeat(32);
    let cases: Vec<(String, u16, &'static str)> = vec![
        (
            token(1),
            410,
            r#"{"reason":"Unregistered","timestamp":1700000000000}"#,
        ),
        (token(2), 400, r#"{"reason":"BadDeviceToken"}"#),
        (token(3), 410, r#"{"reason":"ExpiredToken"}"#),
        (token(4), 400, r#"{"reason":"BadTopic"}"#),
        (token(5), 429, r#"{"reason":"TooManyRequests"}"#),
        (token(6), 503, "not json"),
        (token(7), 200, ""),
    ];
    let answers: std::collections::HashMap<String, (u16, &'static str)> = cases
        .iter()
        .map(|(t, s, b)| (format!("/3/device/{t}"), (*s, *b)))
        .collect();
    let (production, _log) = spawn_apns(Arc::new(move |p: &str, _: usize| {
        answers.get(p).copied().unwrap_or((500, ""))
    }));
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let registered: Vec<(String, String)> = cases
        .iter()
        .enumerate()
        .map(|(i, (t, _, _))| (format!("phone-{i}"), t.clone()))
        .collect();
    let devices = SettingsDb::open_in_memory().await.expect("open");
    for (id, t) in &registered {
        devices
            .apns_device_set(id, t, ApnsEnvironment::Production, None)
            .await
            .expect("register");
    }

    let err = notify_push_via(
        &sender,
        &config(&vars.toml("apns", "")),
        Some(&devices),
        NotifyHeading::Question,
        &question(),
    )
    .await
    .expect_err("six phones refused");

    let NotifyError::Phones { total, failures } = &err else {
        panic!("{err}");
    };
    /// A phone, what Apple answered for it, and whether its token was dropped.
    type Outcome = (String, Option<(u16, ApnsReason)>, bool);
    let got: Vec<Outcome> = failures
        .iter()
        .map(|f| {
            let rejected = match &f.error {
                NotifyError::ApnsRejected { status, reason } => Some((*status, reason.clone())),
                _ => None,
            };
            (f.device_id.clone(), rejected, f.token_dropped)
        })
        .collect();
    let left: Vec<String> = devices
        .apns_devices()
        .await
        .expect("read")
        .into_iter()
        .map(|d| d.device_id)
        .collect();
    assert_eq!(
        (*total, got, left),
        (
            7,
            vec![
                (
                    "phone-0".to_owned(),
                    Some((410, ApnsReason::Unregistered)),
                    true
                ),
                (
                    "phone-1".to_owned(),
                    Some((400, ApnsReason::BadDeviceToken)),
                    true
                ),
                (
                    "phone-2".to_owned(),
                    Some((410, ApnsReason::ExpiredToken)),
                    true
                ),
                (
                    "phone-3".to_owned(),
                    Some((400, ApnsReason::BadTopic)),
                    false
                ),
                (
                    "phone-4".to_owned(),
                    Some((429, ApnsReason::TooManyRequests)),
                    false
                ),
                (
                    "phone-5".to_owned(),
                    Some((503, ApnsReason::Unreadable)),
                    false
                ),
            ],
            vec![
                "phone-3".to_owned(),
                "phone-4".to_owned(),
                "phone-5".to_owned(),
                "phone-6".to_owned()
            ],
        )
    );
    let text = err.to_string();
    assert!(
        text.starts_with("Apple push failed for 6 of 7 phones")
            && text.contains(
                "phone phone-0: Apple refused the push: HTTP 410 Unregistered (token dropped)"
            ),
        "{text}"
    );
}

#[tokio::test]
async fn both_declared_sinks_take_every_notice_and_only_ntfy_carries_the_title() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("BOTH", &key_path);
    let (ntfy, ntfy_log) = spawn_recording_fixture_server(200, Vec::new());
    let (production, apns_log) = spawn_apns(accept_all());
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;

    let receipt = notify_push_via(
        &sender,
        &config(&vars.toml("ntfy,apns", &format!("url = \"{ntfy}/hylla-q\"\n"))),
        Some(&devices),
        NotifyHeading::Question,
        &question(),
    )
    .await
    .expect("sent");

    assert_eq!(
        receipt,
        NotifyReceipt::Sent {
            sinks: vec![
                SinkReceipt::Ntfy { status: 200 },
                SinkReceipt::Apns { phones: 1 }
            ]
        }
    );
    let ntfy_seen = ntfy_log.lock().expect("log");
    let apns_seen = apns_log.lock().expect("log");
    assert_eq!(
        (
            ntfy_seen.len(),
            String::from_utf8(ntfy_seen[0].body.clone()).expect("utf-8"),
            apns_seen.len(),
            String::from_utf8(apns_seen[0].body.clone())
                .expect("utf-8")
                .contains(QUESTION_TITLE),
        ),
        (1, QUESTION_TITLE.to_owned(), 1, false)
    );
}

#[tokio::test]
async fn one_failing_sink_never_keeps_the_notice_from_the_other() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("ONEFAILS", &key_path);
    let (ntfy, ntfy_log) = spawn_recording_fixture_server(500, Vec::new());
    let (production, apns_log) = spawn_apns(accept_all());
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;

    let err = notify_push_via(
        &sender,
        &config(&vars.toml("ntfy,apns", &format!("url = \"{ntfy}/hylla-q\"\n"))),
        Some(&devices),
        NotifyHeading::Question,
        &question(),
    )
    .await
    .expect_err("ntfy refused");

    assert!(
        matches!(
            &err,
            NotifyError::Sinks { delivered, failures }
                if delivered == &[SinkReceipt::Apns { phones: 1 }]
                    && matches!(failures.as_slice(), [NotifyError::Rejected { status: 500 }])
        ),
        "{err}"
    );
    assert_eq!(
        (
            ntfy_log.lock().expect("log").len(),
            apns_log.lock().expect("log").len()
        ),
        (1, 1)
    );
    assert!(err.to_string().contains("(delivered: apns)"), "{err}");
}

#[tokio::test]
async fn no_store_no_phone_an_unset_variable_or_a_bad_key_is_loud_and_sends_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("LOUD", &key_path);
    let (production, log) = spawn_apns(accept_all());
    let sender = ApnsSender::new(
        ApnsEndpoints::trusting(production.clone(), production, CA_PEM).expect("roots"),
    );
    let declared = config(&vars.toml("apns", ""));

    let no_store = ask(&sender, &declared, None).await.expect_err("no store");
    let empty = phones(&[]).await;
    let no_phone = ask(&sender, &declared, Some(&empty))
        .await
        .expect_err("no phone");

    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;
    // SAFETY: as in `Vars::set`.
    unsafe { std::env::remove_var(&vars.key_id) };
    let unset = ask(&sender, &declared, Some(&devices))
        .await
        .expect_err("unset key id");
    // SAFETY: as in `Vars::set`.
    unsafe { std::env::set_var(&vars.key_id, KEY_ID) };

    let not_a_key = dir.path().join("not-a-key.p8");
    std::fs::write(
        &not_a_key,
        "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
    )
    .expect("write");
    // SAFETY: as in `Vars::set`.
    unsafe { std::env::set_var(&vars.key_path, &not_a_key) };
    let bad_key = ask(&sender, &declared, Some(&devices))
        .await
        .expect_err("bad key");
    // SAFETY: as in `Vars::set`.
    unsafe { std::env::set_var(&vars.key_path, dir.path().join("missing.p8")) };
    let missing = ask(&sender, &declared, Some(&devices))
        .await
        .expect_err("missing key");

    assert!(matches!(no_store, NotifyError::NoDeviceStore), "{no_store}");
    assert!(matches!(no_phone, NotifyError::NoApnsDevice), "{no_phone}");
    assert!(matches!(unset, NotifyError::ApnsCredential(_)), "{unset}");
    assert!(unset.to_string().contains(&vars.key_id), "{unset}");
    for err in [&bad_key, &missing] {
        assert!(
            matches!(err, NotifyError::ApnsKey { var, .. } if *var == vars.key_path),
            "{err}"
        );
        assert!(
            !err.to_string()
                .contains(dir.path().to_str().expect("utf-8"))
        );
    }
    assert!(log.lock().expect("log").is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_hung_apple_host_fires_the_declared_timeout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (key_path, _) = throwaway_key(dir.path());
    let vars = Vars::set("HUNG", &key_path);
    let silent =
        Url::parse(&spawn_silent_server().replacen("http://", "https://", 1)).expect("a URL");
    let sender =
        ApnsSender::new(ApnsEndpoints::trusting(silent.clone(), silent, CA_PEM).expect("roots"));
    let devices = phones(&[("p", PRODUCTION_TOKEN, ApnsEnvironment::Production)]).await;
    let declared = config(
        &vars
            .toml("apns", "")
            .replace("timeout_ms = 5000", "timeout_ms = 300"),
    );
    let started = std::time::Instant::now();

    let err = tokio::time::timeout(
        Duration::from_secs(10),
        ask(&sender, &declared, Some(&devices)),
    )
    .await
    .expect("the sender bounded itself")
    .expect_err("timed out");

    assert!(
        matches!(
            &err,
            NotifyError::Phones { failures, .. }
                if matches!(failures[0].error, NotifyError::Timeout { timeout_ms: 300, .. })
        ),
        "{err}"
    );
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[test]
fn every_named_reason_round_trips_and_anything_else_is_kept_only_if_name_shaped() {
    for (name, reason) in NAMED {
        assert_eq!(ApnsReason::parse(name), *reason);
        assert_eq!(reason.as_str(), *name);
        assert_eq!(
            ApnsReason::from_body(format!(r#"{{"reason":"{name}"}}"#).as_bytes()),
            *reason
        );
    }
    assert_eq!(
        ApnsReason::from_body(br#"{"reason":"BrandNewReason"}"#),
        ApnsReason::Other("BrandNewReason".to_owned())
    );
    for unreadable in [
        &b""[..],
        b"<html>",
        br#"{"reason":"has spaces in it"}"#,
        br#"{"reason":""}"#,
        br#"{"status":"x"}"#,
    ] {
        assert_eq!(ApnsReason::from_body(unreadable), ApnsReason::Unreadable);
    }
    let dead: Vec<&str> = NAMED
        .iter()
        .filter(|(_, r)| r.token_is_dead())
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(dead, ["BadDeviceToken", "ExpiredToken", "Unregistered"]);
}

#[test]
fn base64_matches_rfc_4648_vectors_in_both_directions() {
    for (plain, encoded) in [
        ("", ""),
        ("f", "Zg"),
        ("fo", "Zm8"),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg"),
        ("fooba", "Zm9vYmE"),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64url(plain.as_bytes()), encoded);
        assert_eq!(base64_decode(encoded).as_deref(), Some(plain.as_bytes()));
    }
    assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    assert_eq!(base64_decode("+/8=").as_deref(), Some(&[0xfb, 0xff][..]));
    assert_eq!(
        base64_decode("Zm9v\r\nYmFy").as_deref(),
        Some(&b"foobar"[..])
    );
    assert_eq!(base64_decode("Zg==Zg"), None);
    assert_eq!(base64_decode("Zm9*"), None);
}

#[test]
fn a_pkcs8_key_as_openssl_writes_it_signs_a_verifiable_token() {
    let der = pkcs8_from_pem(std::str::from_utf8(SIGNING_KEY_P8).expect("ascii")).expect("pem");
    let key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &SystemRandom::new())
            .expect("a P-256 PKCS#8 key with its public half, as Apple's .p8");
    let jwt = sign_jwt(&key, KEY_ID, TEAM, 1_800_000_000).expect("signed");
    let (header, claims) = verified_claims(&jwt, key.public_key().as_ref());
    assert_eq!(
        (header, claims),
        (
            serde_json::json!({"alg": "ES256", "kid": KEY_ID}),
            serde_json::json!({"iss": TEAM, "iat": 1_800_000_000u64})
        )
    );
    assert_eq!(pkcs8_from_pem("-----BEGIN CERTIFICATE-----\nAAAA"), None);
}

/// Debug output reaches logs and panic messages, so no form of it may carry
/// the team id, the key id, the key's path or a signed token.
#[test]
fn no_debug_form_shows_the_team_the_key_id_the_key_path_or_the_token() {
    const KEY_PATH: &str = "/Users/someone/keys/AuthKey_SECRETPATH.p8";
    const JWT: &str = "eyJhbGciOiJFUzI1NiJ9.eyJpc3MiOiJTRUNSRVQifQ.SIGNATUREBYTES";
    let credentials = Credentials {
        team_id: TEAM.to_owned(),
        key_id: KEY_ID.to_owned(),
        key_path: KEY_PATH.to_owned(),
    };
    let minted = Minted {
        credentials: credentials.clone(),
        issued_at: 1_800_000_000,
        jwt: JWT.to_owned(),
    };
    let cache = TokenCache::default();
    cache
        .bearer(&credentials, 1_800_000_000, |_| Ok(JWT.to_owned()))
        .expect("held");
    let sender = ApnsSender::new(ApnsEndpoints::apple());
    sender
        .tokens
        .bearer(&credentials, 1_800_000_000, |_| Ok(JWT.to_owned()))
        .expect("held");

    let forms = [
        format!("{credentials:?}"),
        format!("{credentials:#?}"),
        format!("{minted:?}"),
        format!("{minted:#?}"),
        format!("{cache:?}"),
        format!("{cache:#?}"),
        format!("{sender:?}"),
        format!("{sender:#?}"),
    ];
    for form in &forms {
        for secret in [
            TEAM,
            KEY_ID,
            KEY_PATH,
            "SECRETPATH",
            JWT,
            "eyJ",
            "SIGNATUREBYTES",
        ] {
            assert!(!form.contains(secret), "{secret} shown in {form}");
        }
    }
    assert!(
        forms[6].contains("held_since: Some(1800000000)")
            && forms[7].contains("api.push.apple.com"),
        "the sender still says whether it holds a token, and where it sends: {}",
        forms[7]
    );
    let _held = cache.0.lock().expect("lock");
    assert_eq!(
        format!("{cache:?}"),
        "TokenCache { held_since: <in use> }",
        "formatting while the lock is held returns rather than deadlocks"
    );
}

#[test]
fn the_apple_endpoints_are_apples_own_hosts() {
    let apple = ApnsEndpoints::apple();
    assert_eq!(
        (
            apple.base(ApnsEnvironment::Production).as_str(),
            apple.base(ApnsEnvironment::Sandbox).as_str(),
            apple.roots.len(),
        ),
        (
            "https://api.push.apple.com/",
            "https://api.sandbox.push.apple.com/",
            0
        )
    );
}
