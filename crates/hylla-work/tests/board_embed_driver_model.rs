//! The board embedding driver's model adapter: how a failed request is
//! classed, what a provider-wide failure, a refused text and a too-long text
//! leave in the store, and that dropping a call ends its HTTP request.

#[path = "support/board_embed_rig.rs"]
mod rig;

use std::time::Duration;

use hylla_board_embed::{Declared, Model, ModelFailure, Pieces, Prepared};
use hylla_llm::{EmbeddingHookError, LlmError};
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_cancellation_probe};
use hylla_work::board_embed::failure_class;
use rig::{DIM, Provider, Rig, START_MS, limits, until_idle};

const BODY: &str = "sk-not-a-key the texts sent";

fn status(status: u16) -> LlmError {
    LlmError::Status {
        status,
        body: BODY.to_owned(),
    }
}

#[test]
fn a_failure_the_text_may_cause_is_a_request_failure() {
    let request = [400, 413, 422].map(status).into_iter().chain([
        LlmError::Timeout {
            connect_phase: false,
        },
        LlmError::Timeout {
            connect_phase: true,
        },
        LlmError::Decode(BODY.to_owned()),
        LlmError::EmptyResult(BODY.to_owned()),
    ]);
    for error in request {
        let class = failure_class(&error);
        let ModelFailure::Request { reason } = &class else {
            panic!("{error:?} is a request failure, got {class:?}");
        };
        assert!(
            !reason.contains("sk-") && !reason.contains("texts sent"),
            "{reason}"
        );
    }
    let wide = [401, 402, 403, 404, 408, 409, 500]
        .map(status)
        .into_iter()
        .chain([
            LlmError::Transport(BODY.to_owned()),
            LlmError::WidthMismatch {
                declared: 16,
                returned: 8,
                index: 0,
            },
            LlmError::EmbeddingAdmission(EmbeddingHookError::AdmissionRefused),
            LlmError::NoContent {
                finish_reason: None,
            },
        ]);
    for error in wide {
        let class = failure_class(&error);
        let ModelFailure::ProviderWide { reason } = &class else {
            panic!("{error:?} is provider-wide, got {class:?}");
        };
        assert!(!reason.contains("sk-"), "{reason}");
        assert!(!reason.contains("texts sent"), "{reason}");
    }
}

#[test]
fn a_rate_limit_an_overload_or_a_gateway_says_later_and_a_server_error_stays_provider_wide() {
    for code in [429, 502, 503, 504] {
        let class = failure_class(&status(code));
        let ModelFailure::Later { reason } = &class else {
            panic!("status {code} says later, got {class:?}");
        };
        assert!(reason.contains(&code.to_string()), "{reason}");
        assert!(
            !reason.contains("sk-") && !reason.contains("texts sent"),
            "{reason}"
        );
    }
    let class = failure_class(&status(500));
    assert!(
        matches!(class, ModelFailure::ProviderWide { .. }),
        "status 500 is provider-wide, got {class:?}"
    );
}

#[tokio::test]
async fn a_provider_wide_failure_pauses_the_provider_and_counts_no_try() {
    let rig = Rig::answering(
        "embed_a",
        false,
        Box::new(|_| EmbeddingsReply::Status(500, r#"{"error":{"message":"down"}}"#.to_owned())),
    )
    .await;
    let card = rig.card("c", "todo", "a card", "text").await;
    let (mut worker, _) = rig.worker();

    worker.turn().await;
    let paused = worker.turn().await;

    assert_eq!(
        paused.wait_ms(&rig::worker_config()),
        limits().first_delay_ms,
        "{paused:?}"
    );
    let (failure, failures, next_probe, _) = rig.state_row();
    assert!(failure.is_some_and(|f| f.contains("500")));
    assert_eq!(failures, 1);
    assert_eq!(next_probe, Some(START_MS + limits().first_delay_ms));
    let row = rig.queue_row(&card.id).expect("queued");
    assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));
}

#[tokio::test]
async fn a_request_refused_for_every_text_pauses_and_counts_no_try() {
    let rig = Rig::answering(
        "embed_a",
        false,
        Box::new(|_| EmbeddingsReply::Status(400, r#"{"error":{"message":"bad"}}"#.to_owned())),
    )
    .await;
    let card = rig.card("c", "todo", "a card", "text").await;
    let (mut worker, _) = rig.worker();

    worker.turn().await;
    let paused = worker.turn().await;

    assert_eq!(
        paused.wait_ms(&rig::worker_config()),
        limits().first_delay_ms,
        "{paused:?}"
    );
    let (failure, failures, _, _) = rig.state_row();
    assert!(failure.is_some_and(|f| f.contains("400")));
    assert_eq!(failures, 1);
    let row = rig.queue_row(&card.id).expect("queued");
    assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));
}

#[tokio::test]
async fn one_refused_text_counts_its_own_try_and_the_rest_are_embedded() {
    let rig = Rig::answering(
        "embed_a",
        false,
        Box::new(|call| {
            if call.inputs.iter().any(|text| text.contains("poison")) {
                EmbeddingsReply::Status(400, r#"{"error":{"message":"bad input"}}"#.to_owned())
            } else {
                rig::vectors(call)
            }
        }),
    )
    .await;
    let good = rig.card("a", "todo", "fine", "words").await;
    let bad = rig.card("b", "todo", "poison", "words").await;
    let also = rig.card("c", "todo", "also fine", "words").await;
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    assert_eq!(rig.open_vectors(&good.id), 1);
    assert_eq!(rig.open_vectors(&also.id), 1);
    assert_eq!(rig.open_vectors(&bad.id), 0);
    let row = rig.queue_row(&bad.id).expect("queued");
    assert_eq!((row.state.as_str(), row.tries), ("waiting", 1));
    assert!(
        row.last_error.as_deref().is_some_and(|e| e.contains("400")),
        "{row:?}"
    );
}

#[tokio::test]
async fn a_text_too_long_for_the_model_is_marked_and_never_sent() {
    let rig = Rig::answering("embed_short", false, Box::new(rig::vectors)).await;
    let short = rig.card("a", "todo", "a", "b").await;
    let long_body = "many different words ".repeat(40);
    let long = rig.card("b", "todo", "long", &long_body).await;
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    assert_eq!(
        rig.sent(),
        vec!["a\n\nb".to_owned()],
        "the long text stays here"
    );
    assert_eq!(rig.open_vectors(&short.id), 1);
    assert_eq!(rig.open_vectors(&long.id), 0);
    let row = rig.queue_row(&long.id).expect("marked");
    assert_eq!(row.state, "too_long");
}

#[tokio::test]
async fn dropping_the_call_ends_its_http_request() {
    let (url, probe) = spawn_cancellation_probe();
    let rig = Rig::new("embed_a", false, Some(DIM), Provider::At(url)).await;
    let ports = rig.ports();
    let Declared::Usable { generation } = ports.pieces.declared().await.expect("declared") else {
        panic!("usable");
    };
    assert_eq!(
        ports.model.prepare(&generation).await.expect("prepare"),
        Prepared::Ready
    );
    let requests = ports.model.requests();

    // The provider's declared timeout is far past this bound, so only the
    // adapter's own timeout can end the call within it.
    let answer = tokio::time::timeout(
        Duration::from_secs(10),
        ports
            .model
            .embed(&generation, vec!["hello".to_owned()], 300),
    )
    .await
    .expect("the adapter's timeout ended the call");

    assert!(
        matches!(answer, Err(ModelFailure::Request { .. })),
        "{answer:?}"
    );
    probe
        .arrived
        .await
        .expect("the request reached the provider");
    // The provider's own timeout is far longer than this bound, so only the
    // dropped call can have closed the connection within it.
    let closed = tokio::time::timeout(Duration::from_secs(10), probe.disconnected)
        .await
        .expect("the connection closed")
        .expect("probe");
    closed.expect("closed cleanly");
    assert_eq!(requests.attempts(), 1, "the attempt is counted");
    assert_eq!(requests.completed(), 0, "and it never completed");
    assert_eq!(
        ports
            .model
            .embed("another", vec!["hello".to_owned()], 300)
            .await,
        Err(ModelFailure::OtherModel),
        "a generation it is not bound to sends nothing"
    );
    assert_eq!(requests.attempts(), 1);
}
