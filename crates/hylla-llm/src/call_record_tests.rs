use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;

use hylla_test_support::fixture_server::{spawn_scripted_chat_server, spawn_silent_server};

use super::*;
use crate::call_record::RecordError;

/// Generous enough that a local fixture answers well inside it.
const BOUND: Duration = Duration::from_secs(10);

/// A key no real provider issues. The quote and backslash make JSON escape it,
/// so both spellings of the key are exercised.
const SENTINEL_KEY: &str = r#"sk-sentinel-"q\b-0042"#;

const OLLAMA: &str = include_str!("../tests/fixtures/chat_completions_response.json");

const WITH_COST: &str = r#"{"choices":[{"message":{"content":"OK"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":15,"total_tokens":25,"completion_tokens_details":{"reasoning_tokens":5},"cost":0.0012}}"#;

struct Started {
    model: String,
    endpoint: String,
    request_body: Vec<u8>,
}

struct Ended {
    status: Option<u16>,
    response_body: Option<Vec<u8>>,
    usage: Option<Usage>,
    outcome: ModelCallOutcome,
}

#[derive(Default)]
struct Recorder {
    fail_begin: bool,
    fail_finish: bool,
    started: Mutex<Vec<Started>>,
    ended: Mutex<Vec<Ended>>,
}

#[async_trait::async_trait]
impl ModelCallRecorder for Recorder {
    async fn begin(&self, call: &ModelCallStart<'_>) -> Result<(), RecordError> {
        if self.fail_begin {
            return Err(RecordError::new("begin refused"));
        }
        self.started.lock().expect("start log").push(Started {
            model: call.model.to_owned(),
            endpoint: call.endpoint.to_owned(),
            request_body: call.request_body.to_vec(),
        });
        Ok(())
    }

    async fn finish(&self, call: &ModelCallEnd<'_>) -> Result<(), RecordError> {
        self.ended.lock().expect("end log").push(Ended {
            status: call.status,
            response_body: call.response_body.map(<[u8]>::to_vec),
            usage: call.usage.cloned(),
            outcome: call.outcome,
        });
        if self.fail_finish {
            return Err(RecordError::new("finish refused"));
        }
        Ok(())
    }
}

impl Recorder {
    fn failing_begin() -> Self {
        Self {
            fail_begin: true,
            ..Self::default()
        }
    }

    fn failing_finish() -> Self {
        Self {
            fail_finish: true,
            ..Self::default()
        }
    }

    fn only_start(&self) -> Started {
        let mut log = self.started.lock().expect("start log");
        assert_eq!(log.len(), 1, "exactly one begin");
        log.remove(0)
    }

    fn only_end(&self) -> Ended {
        let mut log = self.ended.lock().expect("end log");
        assert_eq!(log.len(), 1, "exactly one finish");
        log.remove(0)
    }
}

fn client(base_url: impl Into<String>, key: Option<&str>) -> OpenAiCompat {
    OpenAiCompat::new(base_url, "m", key.map(str::to_owned), BOUND, BOUND)
        .expect("timed client builds")
}

/// One recorded single-message call, under a hang guard.
async fn say(
    chat: &OpenAiCompat,
    prompt: &str,
    recorder: &Recorder,
) -> Result<ConversationCompletion, LlmError> {
    let messages = [ConversationMessage::user(prompt)];
    let request = ConversationRequest {
        messages: &messages,
        tools: &[],
    };
    tokio::time::timeout(
        BOUND,
        chat.complete_conversation_recorded(request, recorder),
    )
    .await
    .expect("the call ends before the hang guard")
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// The key as JSON writes it inside a string.
fn escaped(key: &str) -> String {
    let quoted = serde_json::to_string(key).expect("a string serializes");
    quoted[1..quoted.len() - 1].to_owned()
}

/// Answers one chat request with `status` and that request's own
/// `Authorization` value as the reply's content, as a careless provider might
/// echo a header back. Records the request body it read.
fn spawn_authorization_echo_server(status: u16) -> (String, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut authorization = String::new();
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.trim_end().split_once(':') {
                match name.trim().to_ascii_lowercase().as_str() {
                    "authorization" => value.trim().clone_into(&mut authorization),
                    "content-length" => length = value.trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        let mut body = vec![0u8; length];
        // A short read leaves a truncated body for the test to fail on.
        let _ = reader.read_exact(&mut body);
        if let Ok(mut entries) = log.lock() {
            entries.push(body);
        }
        let reply = serde_json::json!({
            "choices": [{"message": {"content": authorization}, "finish_reason": "stop"}]
        })
        .to_string();
        // A client that already hung up leaves nowhere to report a write to.
        let _ = write!(
            stream,
            "HTTP/1.1 {status} Echo\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
    });
    (format!("http://{addr}"), seen)
}

/// The recorder gets exactly the bytes that were posted, and the response
/// bytes, status, usage and outcome of a completed call.
#[tokio::test]
async fn recorded_request_bytes_equal_the_posted_bytes() {
    let (base_url, seen) = spawn_scripted_chat_server(vec![(200, OLLAMA.as_bytes().to_vec())]);
    let chat = client(base_url, Some(SENTINEL_KEY))
        .with_reasoning_effort("low")
        .with_request_extra(r#"{"provider":{"only":["together"]}}"#)
        .expect("a key-free extra is accepted");
    let recorder = Recorder::default();

    let done = say(&chat, "Say OK", &recorder)
        .await
        .expect("recorded call completes");

    let posted = seen.lock().expect("fixture log").clone();
    assert_eq!(posted.len(), 1, "one request left: {posted:?}");
    let start = recorder.only_start();
    assert_eq!(start.request_body, posted[0].body);
    assert_eq!(start.model, "m");
    assert!(
        start.endpoint.ends_with("/chat/completions"),
        "{}",
        start.endpoint
    );
    assert_eq!(
        posted[0].header_values("content-type"),
        ["application/json"]
    );

    let end = recorder.only_end();
    assert_eq!(end.status, Some(200));
    assert_eq!(end.response_body.as_deref(), Some(OLLAMA.as_bytes()));
    assert_eq!(end.outcome, ModelCallOutcome::Completed);
    assert_eq!(end.usage, done.usage);
}

/// Passing a recorder changes nothing on the wire: the same conversation posts
/// the same bytes and content type with and without one.
#[tokio::test]
async fn a_recorded_and_an_unrecorded_call_post_the_same_bytes() {
    let reply = OLLAMA.as_bytes().to_vec();
    let (base_url, seen) = spawn_scripted_chat_server(vec![(200, reply.clone()), (200, reply)]);
    let chat = client(base_url, None);
    let messages = [ConversationMessage::user("Say OK")];
    let request = ConversationRequest {
        messages: &messages,
        tools: &[],
    };

    chat.complete_conversation(request)
        .await
        .expect("unrecorded call completes");
    chat.complete_conversation_recorded(request, &Recorder::default())
        .await
        .expect("recorded call completes");

    let posted = seen.lock().expect("fixture log").clone();
    assert_eq!(posted.len(), 2, "both calls left: {posted:?}");
    assert_eq!(posted[0].body, posted[1].body);
    assert_eq!(
        posted[0].header_values("content-type"),
        posted[1].header_values("content-type")
    );
}

/// The key reaches the provider in the header and, here, in the prompt and
/// the echoed reply too, yet neither recorded body holds it in either
/// spelling. The positive checks prove the key really was in both bodies.
#[tokio::test]
async fn a_sentinel_key_appears_in_neither_recorded_body() {
    let (base_url, seen) = spawn_authorization_echo_server(200);
    let chat = client(base_url, Some(SENTINEL_KEY));
    let recorder = Recorder::default();
    let escaped_key = escaped(SENTINEL_KEY);

    let done = say(&chat, &format!("my key is {SENTINEL_KEY}"), &recorder)
        .await
        .expect("echoed call completes");

    assert_eq!(
        done.message.content.as_deref(),
        Some(format!("Bearer {SENTINEL_KEY}").as_str()),
        "the server echoed the header"
    );
    let posted = seen.lock().expect("echo log").clone();
    assert_eq!(posted.len(), 1);
    assert!(contains(&posted[0], &escaped_key), "the key was posted");

    let start = recorder.only_start();
    let end = recorder.only_end();
    let response = end.response_body.expect("a response arrived");
    for body in [&start.request_body, &response] {
        let text = String::from_utf8_lossy(body);
        assert!(!contains(body, SENTINEL_KEY), "{text}");
        assert!(!contains(body, &escaped_key), "{text}");
        assert!(contains(body, crate::REDACTED_API_KEY), "{text}");
    }
    assert!(!start.endpoint.contains(SENTINEL_KEY));
}

/// An error reply that echoes the key is scrubbed the same way, even though
/// the returned error still carries it.
#[tokio::test]
async fn a_sentinel_key_echoed_in_an_error_reply_is_scrubbed() {
    let (base_url, _seen) = spawn_authorization_echo_server(401);
    let chat = client(base_url, Some(SENTINEL_KEY));
    let recorder = Recorder::default();
    let escaped_key = escaped(SENTINEL_KEY);

    let err = say(&chat, "Say OK", &recorder)
        .await
        .expect_err("401 fails the call");

    match &err {
        LlmError::Status { status: 401, body } => {
            assert!(body.contains(&escaped_key), "the server echoed the key");
        }
        other => panic!("expected a 401, got {other:?}"),
    }
    let end = recorder.only_end();
    assert_eq!(end.outcome, ModelCallOutcome::Status);
    assert_eq!(end.status, Some(401));
    let response = end.response_body.expect("a response arrived");
    let text = String::from_utf8_lossy(&response);
    assert!(!contains(&response, SENTINEL_KEY), "{text}");
    assert!(!contains(&response, &escaped_key), "{text}");
    assert!(contains(&response, crate::REDACTED_API_KEY), "{text}");
}

/// Credentials in the base URL reach the provider as basic auth but never the
/// recorded endpoint.
#[tokio::test]
async fn url_credentials_are_dropped_from_the_recorded_endpoint() {
    let (base_url, seen) = spawn_scripted_chat_server(vec![(200, OLLAMA.as_bytes().to_vec())]);
    let base_url = base_url.replacen("http://", "http://u-sentinel:pw-sentinel@", 1);
    let recorder = Recorder::default();

    say(&client(base_url, None), "Say OK", &recorder)
        .await
        .expect("recorded call completes");

    let posted = seen.lock().expect("fixture log").clone();
    assert_eq!(posted.len(), 1);
    assert!(
        posted[0]
            .header_values("authorization")
            .iter()
            .any(|value| value.starts_with("Basic ")),
        "the credentials were sent: {:?}",
        posted[0].headers
    );
    let start = recorder.only_start();
    assert!(!start.endpoint.contains("sentinel"), "{}", start.endpoint);
    assert!(
        start.endpoint.ends_with("/chat/completions"),
        "{}",
        start.endpoint
    );
}

/// A key value inside `request_extra` is refused at build, wherever it sits
/// and however the declaration spells it, and the refusal never echoes it.
#[test]
fn a_key_inside_request_extra_is_refused_at_build() {
    let key = "sk-sentinel-0042";
    for declared in [
        r#"{"provider":{"api_key":"sk-sentinel-0042"}}"#,
        r#"{"headers":["Bearer sk-sentinel-0042"]}"#,
        r#"{"sk-sentinel-0042":true}"#,
        // `0` is `0` once parsed, so only a search of the parsed text finds it.
        r#"{"provider":{"api_key":"sk-sentinel-0042"}}"#,
    ] {
        let err = client("http://127.0.0.1:1/v1", Some(key))
            .with_request_extra(declared)
            .err()
            .unwrap_or_else(|| panic!("{declared} must be refused"));
        assert!(
            matches!(err, LlmError::RequestExtraHoldsApiKey),
            "{declared}: {err:?}"
        );
        assert!(!err.to_string().contains(key), "{err}");
    }

    let declared = r#"{"provider":{"api_key":"sk-sentinel-0042"}}"#;
    client("http://127.0.0.1:1/v1", Some("sk-other"))
        .with_request_extra(declared)
        .expect("another key's client accepts it");
    client("http://127.0.0.1:1/v1", None)
        .with_request_extra(declared)
        .expect("a keyless client accepts it");
}

/// A rate limit is recorded as a status outcome with the body that arrived.
#[tokio::test]
async fn a_429_is_recorded_with_its_status_and_body() {
    let limited = br#"{"error":{"message":"rate limited"}}"#;
    let (base_url, _seen) = spawn_scripted_chat_server(vec![(429, limited.to_vec())]);
    let recorder = Recorder::default();

    let err = say(&client(base_url, None), "Say OK", &recorder)
        .await
        .expect_err("429 fails the call");

    assert!(
        matches!(err, LlmError::Status { status: 429, .. }),
        "{err:?}"
    );
    let end = recorder.only_end();
    assert_eq!(end.outcome, ModelCallOutcome::Status);
    assert_eq!(end.status, Some(429));
    assert_eq!(end.response_body.as_deref(), Some(&limited[..]));
    assert_eq!(end.usage, None);
}

/// A timeout is recorded with no status and no response body, because none
/// arrived; a refused connection is recorded the same way as transport.
#[tokio::test]
async fn a_timeout_and_a_refused_connection_are_recorded_without_a_body() {
    let silent = spawn_silent_server();
    let short = Duration::from_millis(150);
    let chat = OpenAiCompat::new(silent, "m", None, short, short).expect("timed client builds");
    let recorder = Recorder::default();

    let err = say(&chat, "Say OK", &recorder)
        .await
        .expect_err("silent peer times out");

    assert!(matches!(err, LlmError::Timeout { .. }), "{err:?}");
    recorder.only_start();
    let end = recorder.only_end();
    assert_eq!(end.outcome, ModelCallOutcome::Timeout);
    assert_eq!(end.status, None);
    assert_eq!(end.response_body, None);
    assert_eq!(end.usage, None);

    let recorder = Recorder::default();
    let err = say(&client("http://127.0.0.1:1", None), "Say OK", &recorder)
        .await
        .expect_err("closed port fails");
    assert!(matches!(err, LlmError::Transport(_)), "{err:?}");
    let end = recorder.only_end();
    assert_eq!(end.outcome, ModelCallOutcome::Transport);
    assert_eq!((end.status, end.response_body), (None, None));
}

/// A success status whose body is not a completion is recorded as a decode
/// outcome with the body that arrived.
#[tokio::test]
async fn an_undecodable_reply_is_recorded_with_its_body() {
    let (base_url, _seen) = spawn_scripted_chat_server(vec![(200, b"not json".to_vec())]);
    let recorder = Recorder::default();

    let err = say(&client(base_url, None), "Say OK", &recorder)
        .await
        .expect_err("not json fails");

    assert!(matches!(err, LlmError::Decode(_)), "{err:?}");
    let end = recorder.only_end();
    assert_eq!(end.outcome, ModelCallOutcome::Decode);
    assert_eq!(end.status, Some(200));
    assert_eq!(end.response_body.as_deref(), Some(&b"not json"[..]));
}

/// A begin failure sends nothing: the server sees zero requests until a
/// control call shows it was listening.
#[tokio::test]
async fn a_begin_failure_sends_nothing() {
    let (base_url, seen) = spawn_scripted_chat_server(vec![(200, OLLAMA.as_bytes().to_vec())]);
    let chat = client(base_url, None);
    let recorder = Recorder::failing_begin();

    let err = say(&chat, "Say OK", &recorder)
        .await
        .expect_err("begin failure fails the call");

    assert!(
        matches!(
            &err,
            LlmError::Recorder {
                stage: RecordStage::Begin,
                source: None,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(seen.lock().expect("fixture log").is_empty(), "sent anyway");
    assert!(recorder.ended.lock().expect("end log").is_empty());

    say(&chat, "Say OK", &Recorder::default())
        .await
        .expect("control call reaches the server");
    assert_eq!(seen.lock().expect("fixture log").len(), 1);
}

/// A finish failure is returned after the response arrived, in place of the
/// call's result, and keeps the call's own failure when there was one.
#[tokio::test]
async fn a_finish_failure_returns_the_recorder_error_after_the_response() {
    let (base_url, seen) = spawn_scripted_chat_server(vec![
        (200, OLLAMA.as_bytes().to_vec()),
        (503, b"unavailable".to_vec()),
    ]);
    let chat = client(base_url, None);

    let recorder = Recorder::failing_finish();
    let err = say(&chat, "Say OK", &recorder)
        .await
        .expect_err("finish failure fails a completed call");
    assert!(
        matches!(
            &err,
            LlmError::Recorder {
                stage: RecordStage::Finish,
                source: None,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        seen.lock().expect("fixture log").len(),
        1,
        "the request left"
    );
    assert_eq!(recorder.only_end().outcome, ModelCallOutcome::Completed);

    let recorder = Recorder::failing_finish();
    let err = say(&chat, "Say OK", &recorder)
        .await
        .expect_err("finish failure on a failed call");
    match err {
        LlmError::Recorder {
            stage: RecordStage::Finish,
            source: Some(source),
            ..
        } => assert!(
            matches!(*source, LlmError::Status { status: 503, .. }),
            "{source:?}"
        ),
        other => panic!("expected a finish failure keeping the 503, got {other:?}"),
    }
}

/// Usage reaches the recorder with a reported cost, without one, and as
/// `None` when the reply carried no usage at all.
#[tokio::test]
async fn usage_is_recorded_with_and_without_a_reported_cost() {
    let (base_url, _seen) = spawn_scripted_chat_server(vec![
        (200, WITH_COST.as_bytes().to_vec()),
        (200, OLLAMA.as_bytes().to_vec()),
        (
            200,
            br#"{"choices":[{"message":{"content":"OK"}}]}"#.to_vec(),
        ),
    ]);
    let chat = client(base_url, None);

    let mut recorded = Vec::new();
    for _ in 0..3 {
        let recorder = Recorder::default();
        say(&chat, "Say OK", &recorder).await.expect("completes");
        recorded.push(recorder.only_end().usage);
    }

    assert_eq!(
        recorded,
        [
            Some(Usage {
                prompt_tokens: 10,
                completion_tokens: 15,
                total_tokens: 25,
                reasoning_tokens: Some(5),
                cost: Some(0.0012),
            }),
            Some(Usage {
                prompt_tokens: 12,
                completion_tokens: 50,
                total_tokens: 62,
                reasoning_tokens: None,
                cost: None,
            }),
            None,
        ]
    );
}

/// A key too short to be a secret is searched for nowhere: a one-letter or
/// word-like placeholder key of a local gateway sits inside ordinary field
/// names and values.
#[test]
fn a_short_placeholder_key_refuses_no_honest_request_extra() {
    for (key, declared) in [
        ("x", r#"{"max_tokens":512}"#),
        ("a", r#"{"reasoning":{"max_tokens":1}}"#),
        ("ollama", r#"{"provider":"ollama"}"#),
        ("1234567", r#"{"seed":1234567}"#),
    ] {
        client("http://127.0.0.1:1/v1", Some(key))
            .with_request_extra(declared)
            .unwrap_or_else(|err| panic!("key {key:?} with {declared}: {err:?}"));
    }

    // The shortest key that is searched for is still refused.
    let err = client("http://127.0.0.1:1/v1", Some("12345678"))
        .with_request_extra(r#"{"seed":12345678}"#)
        .err()
        .expect("a key of the least length is refused");
    assert!(matches!(err, LlmError::RequestExtraHoldsApiKey), "{err:?}");
}
