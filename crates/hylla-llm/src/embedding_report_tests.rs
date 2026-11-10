use std::sync::Mutex;

use hylla_test_support::fixture_server::{
    spawn_recording_fixture_server, spawn_repeating_fixture_server,
};

use super::*;
use crate::{EmbeddingHookError, EmbeddingRequestObserver};

#[derive(Default)]
struct Observer {
    reports: Mutex<Vec<EmbeddingRequestReport>>,
    reservations: Mutex<usize>,
    cap: Option<usize>,
    fail_observation: bool,
}

impl EmbeddingRequestObserver for Observer {
    fn admit(&self, inputs: &[&str]) -> Result<(), EmbeddingHookError> {
        let mut count = self.reservations.lock().expect("reservation lock");
        if self.cap.is_some_and(|cap| *count + inputs.len() > cap) {
            return Err(EmbeddingHookError::AdmissionRefused);
        }
        *count += inputs.len();
        Ok(())
    }

    fn observe(&self, report: &EmbeddingRequestReport) -> Result<(), EmbeddingHookError> {
        if self.fail_observation {
            return Err(EmbeddingHookError::ObserverFailed);
        }
        self.reports
            .lock()
            .expect("report lock")
            .push(report.clone());
        Ok(())
    }
}

fn client(url: String, observer: Arc<Observer>) -> OpenAiCompat {
    OpenAiCompat::new(
        url,
        "wire-model",
        None,
        Duration::from_secs(2),
        Duration::from_secs(2),
    )
    .expect("bounded client")
    .with_embedding_observer(observer)
}

#[tokio::test]
async fn accepted_missing_and_malformed_usage_reach_the_http_observer() {
    for (usage, expected, outcome) in [
        (
            r#", "usage":{"prompt_tokens":17,"total_tokens":17}"#,
            Some(EmbeddingUsage {
                prompt_tokens: 17,
                total_tokens: Some(17),
            }),
            EmbeddingRequestOutcome::Accepted,
        ),
        (
            r#", "usage":{"prompt_tokens":0}"#,
            Some(EmbeddingUsage {
                prompt_tokens: 0,
                total_tokens: None,
            }),
            EmbeddingRequestOutcome::Accepted,
        ),
        ("", None, EmbeddingRequestOutcome::Accepted),
        (
            r#", "usage":{"total_tokens":17}"#,
            None,
            EmbeddingRequestOutcome::Decode,
        ),
        (
            r#", "usage":{"prompt_tokens":"17"}"#,
            None,
            EmbeddingRequestOutcome::Decode,
        ),
        (
            r#", "usage":{"prompt_tokens":-1}"#,
            None,
            EmbeddingRequestOutcome::Decode,
        ),
    ] {
        let body = format!(r#"{{"data":[{{"index":0,"embedding":[0.5]}}]{usage}}}"#);
        let (url, seen) = spawn_recording_fixture_server(200, body.into_bytes());
        let observer = Arc::new(Observer::default());
        let result = client(url, observer.clone()).embed(&["not retained"]).await;
        if outcome == EmbeddingRequestOutcome::Decode {
            assert!(matches!(result, Err(LlmError::Decode(_))));
        } else {
            assert_eq!(result.expect("accepted"), vec![vec![0.5]]);
        }
        assert_eq!(seen.lock().expect("requests").len(), 1);
        let reports = observer.reports.lock().expect("reports");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].http_requests, 1);
        assert_eq!(reports[0].input_count, 1);
        assert_eq!(reports[0].status, Some(200));
        assert_eq!(reports[0].usage, expected);
        assert_eq!(reports[0].outcome, outcome);
        assert!(reports[0].elapsed > Duration::ZERO);
        assert!(!format!("{:?}", reports[0]).contains("not retained"));
    }
}

#[tokio::test]
async fn status_error_is_observed_and_original_error_is_preserved() {
    let (url, seen) = spawn_recording_fixture_server(
        429,
        br#"{"error":{"message":"provider refusal"},"usage":{"prompt_tokens":7}}"#.to_vec(),
    );
    let observer = Arc::new(Observer::default());
    assert!(matches!(
        client(url, observer.clone()).embed(&["x"]).await,
        Err(LlmError::Status { status: 429, .. })
    ));
    assert_eq!(seen.lock().expect("requests").len(), 1);
    let reports = observer.reports.lock().expect("reports");
    assert_eq!(reports[0].status, Some(429));
    assert_eq!(reports[0].outcome, EmbeddingRequestOutcome::Status);
    assert_eq!(
        reports[0].usage,
        Some(EmbeddingUsage {
            prompt_tokens: 7,
            total_tokens: None
        })
    );
}

#[tokio::test]
async fn preflight_refusal_sends_no_http() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    listener.set_nonblocking(true).expect("nonblocking");
    let observer = Arc::new(Observer {
        cap: Some(0),
        ..Observer::default()
    });
    let adapter = client(
        format!("http://{}", listener.local_addr().expect("address")),
        observer.clone(),
    );
    assert!(matches!(
        adapter.embed(&["x"]).await,
        Err(LlmError::EmbeddingAdmission(_))
    ));
    assert_eq!(
        listener.accept().expect_err("no connection").kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(observer.reports.lock().expect("reports").is_empty());
}

#[tokio::test]
async fn observer_failure_retains_report_and_original_failure() {
    let url =
        hylla_test_support::fixture_server::spawn_fixture_server(500, b"private body".to_vec());
    let observer = Arc::new(Observer {
        fail_observation: true,
        ..Observer::default()
    });
    let error = client(url, observer)
        .embed(&["x"])
        .await
        .expect_err("observer fails");
    match error {
        LlmError::EmbeddingObserver {
            error,
            report,
            source,
        } => {
            assert_eq!(error, EmbeddingHookError::ObserverFailed);
            assert_eq!(report.http_requests, 1);
            assert_eq!(report.outcome, EmbeddingRequestOutcome::Status);
            assert!(!format!("{report:?}").contains("private body"));
            assert!(matches!(
                source.as_deref(),
                Some(LlmError::Status { status: 500, .. })
            ));
        }
        other => panic!("wrong error: {other}"),
    }
}

#[tokio::test]
async fn guard_bisection_counts_each_http_attempt_and_admission_stops_the_next() {
    let body = br#"{"error":{"code":"context_length_exceeded","message":"maximum context length exceeded"}}"#;
    let url = spawn_repeating_fixture_server(400, body.to_vec());
    let observer = Arc::new(Observer {
        cap: Some(3),
        ..Observer::default()
    });
    let adapter = client(url, observer.clone());
    let config = crate::GuardConfig {
        max_input_tokens: 100,
        margin: 0,
        batch: crate::BatchLimits {
            max_batch_tokens: std::num::NonZeroUsize::new(100).expect("budget"),
            max_batch_items: None,
            max_batch_bytes: None,
        },
        flow: crate::flow::FlowPolicy {
            max_in_flight: std::num::NonZeroUsize::new(1).expect("serial"),
            backoff: crate::flow::BackoffPolicy {
                pressure: Vec::new(),
                on_pressure: crate::flow::LimitChange {
                    multiply: 0.5,
                    add: 0,
                },
                on_success: crate::flow::LimitChange {
                    multiply: 1.0,
                    add: 1,
                },
                wait: crate::flow::WaitRule {
                    initial: std::time::Duration::from_millis(20),
                    multiplier: 2.0,
                    max: std::time::Duration::from_millis(200),
                },
                total_wait: std::time::Duration::ZERO,
            },
        },
    };
    // The initial pair and first singleton spend three input reservations;
    // the second singleton must be refused before another HTTP attempt.
    assert!(matches!(
        crate::guard_embed(
            &adapter,
            &["a", "b"],
            &config,
            |_| 1,
            &crate::NeverCancelled
        )
        .await,
        Err(LlmError::EmbeddingAdmission(_))
    ));
    let reports = observer.reports.lock().expect("reports");
    assert_eq!(reports.iter().map(|r| r.http_requests).sum::<u64>(), 2);
    assert_eq!(reports.iter().map(|r| r.input_count).sum::<usize>(), 3);
}
