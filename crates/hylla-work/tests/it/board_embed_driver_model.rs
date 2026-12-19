//! The board embedding driver's model adapter: how a failed request is
//! classed, what a provider-wide failure, a refused text and a too-long text
//! leave in the store, and that dropping a call ends its HTTP request.

use crate::board_embed_rig as rig;

use std::time::Duration;

use hylla_board_embed::{Declared, Model, ModelFailure, Pieces, Prepared};
use hylla_llm::LlmError;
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
fn an_unavailable_embedding_key_names_the_missing_key_without_echoing_details() {
    let class = failure_class(&LlmError::ApiKeyUnavailable {
        reason: BODY.to_owned(),
    });
    assert_eq!(
        class,
        ModelFailure::ProviderWide {
            reason: "the embedding API key is missing".to_owned(),
        }
    );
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

struct Permit(bool);

#[async_trait::async_trait]
impl hylla_board_embed::Admission for Permit {
    async fn admit(&self) -> bool {
        self.0
    }
}

struct PendingAdmission;

#[async_trait::async_trait]
impl hylla_board_embed::Admission for PendingAdmission {
    async fn admit(&self) -> bool {
        std::future::pending().await
    }
}

struct FirstOnly(std::sync::atomic::AtomicBool);

#[async_trait::async_trait]
impl hylla_board_embed::Admission for FirstOnly {
    async fn admit(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::AcqRel)
    }
}

async fn only_first_request(rig: Rig, expected: &[&str]) {
    let ports = rig.ports();
    let Declared::Usable { generation } = ports.pieces.declared().await.unwrap() else {
        panic!("usable")
    };
    ports.model.prepare(&generation).await.unwrap();
    let permission = FirstOnly(true.into());
    let answer = ports
        .model
        .embed(
            &generation,
            vec!["alpha".into(), "beta".into()],
            10000,
            &permission,
        )
        .await;
    if expected == ["alpha"] {
        assert_eq!(
            answer,
            Err(ModelFailure::Partial {
                slots: vec![
                    Some(hylla_board_embed::TextResult::Vector(rig::vector_of(
                        "fixture-single",
                        "alpha"
                    ))),
                    None
                ],
                cause: Box::new(ModelFailure::NotSent),
            })
        );
    } else {
        assert_eq!(answer, Err(ModelFailure::NotSent));
    }
    assert_eq!(rig.sent(), expected);
}

#[tokio::test]
async fn refused_admission_is_not_a_provider_failure() {
    let rig = Rig::answering("embed_a", false, Box::new(rig::vectors)).await;
    let ports = rig.ports();
    let Declared::Usable { generation } = ports.pieces.declared().await.unwrap() else {
        panic!("usable")
    };
    ports.model.prepare(&generation).await.unwrap();
    let result = ports
        .model
        .embed(&generation, vec!["synthetic".into()], 1000, &Permit(false))
        .await;
    assert_eq!(result, Err(ModelFailure::NotSent));
    assert!(rig.sent().is_empty());
    assert_eq!(ports.model.requests().attempts(), 0);
}

mod real_wait {
    use super::*;

    #[tokio::test]
    async fn a_provider_wide_failure_pauses_the_provider_and_counts_no_try() {
        let rig = Rig::answering(
            "embed_a",
            false,
            Box::new(|_| {
                EmbeddingsReply::Status(500, r#"{"error":{"message":"down"}}"#.to_owned())
            }),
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
    async fn eighth_request_reaches_provider_and_ninth_waits_for_next_turn() {
        use hylla_board_embed::Turn;

        let rig = Rig::answering(
            "embed_a",
            false,
            Box::new(|call| {
                if call.inputs.len() == 1 {
                    rig::vectors(call)
                } else {
                    EmbeddingsReply::Status(
                        400,
                        r#"{"error":{"code":"context_length_exceeded"}}"#.into(),
                    )
                }
            }),
        )
        .await;
        let mut cards = Vec::new();
        for title in ["ash", "elm", "oak", "fir", "yew"] {
            let card = rig.card(title, "todo", title, "tree").await;
            cards.push((card.id, format!("{title}\n\ntree")));
        }
        // Tied waiting rows are served in node-id order, not title order.
        cards.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let [a, b, c, d, e] = std::array::from_fn(|i| cards[i].1.as_str());
        let received = || {
            rig.calls
                .lock()
                .expect("receiver log")
                .iter()
                .map(|request| request.inputs.clone())
                .collect::<Vec<_>>()
        };
        let (mut worker, _) = rig.worker();
        assert!(matches!(worker.turn().await, Turn::Closed { .. }));
        assert_eq!(worker.turn().await, Turn::RequestLimit);

        let mut expected = vec![
            vec![a, b, c, d, e],
            vec![a, b],
            vec![a],
            vec![b],
            vec![c, d, e],
            vec![c],
            vec![d, e],
            vec![d],
        ];
        assert_eq!(received(), expected);
        for (id, _) in &cards[..4] {
            assert_eq!(rig.open_vectors(id), 1);
            assert!(rig.queue_row(id).is_none());
        }
        let pending = &cards[4].0;
        assert_eq!(rig.open_vectors(pending), 0);
        let row = rig.queue_row(pending).expect("unsent piece still queued");
        assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));

        assert!(matches!(
            worker.turn().await,
            Turn::Published { embedded: 1, .. }
        ));
        expected.push(vec![e]);
        assert_eq!(received(), expected);
        assert_eq!(rig.open_vectors(pending), 1);
        assert_eq!(rig.queued(), 0);
    }

    #[tokio::test]
    async fn timeout_during_admission_is_not_sent() {
        let rig = Rig::answering("embed_a", false, Box::new(rig::vectors)).await;
        let ports = rig.ports();
        let Declared::Usable { generation } = ports.pieces.declared().await.unwrap() else {
            panic!("usable")
        };
        ports.model.prepare(&generation).await.unwrap();
        let answer = ports
            .model
            .embed(&generation, vec!["alpha".into()], 10, &PendingAdmission)
            .await;
        assert_eq!(answer, Err(ModelFailure::NotSent));
        assert!(rig.sent().is_empty());
    }

    #[tokio::test]
    async fn dropping_adapter_at_second_admission_keeps_first_vector() {
        struct HoldSecond {
            first: std::sync::atomic::AtomicBool,
            blocked: tokio::sync::Notify,
        }
        #[async_trait::async_trait]
        impl hylla_board_embed::Admission for HoldSecond {
            async fn admit(&self) -> bool {
                if self.first.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    return true;
                }
                self.blocked.notify_one();
                std::future::pending().await
            }
        }
        let rig = Rig::answering("embed_single", false, Box::new(rig::vectors)).await;
        let ports = rig.ports();
        let Declared::Usable { generation } = ports.pieces.declared().await.unwrap() else {
            panic!("usable")
        };
        ports.model.prepare(&generation).await.unwrap();
        let permission = HoldSecond {
            first: true.into(),
            blocked: tokio::sync::Notify::new(),
        };
        let mut slots = [None, None];
        tokio::select! {
            result = ports.model.embed_into(&generation, vec!["alpha".into(), "beta".into()], 10000, &permission, &mut slots) => panic!("second admission should block: {result:?}"),
            () = permission.blocked.notified() => (),
        }
        assert_eq!(
            slots,
            [
                Some(hylla_board_embed::TextResult::Vector(rig::vector_of(
                    "fixture-single",
                    "alpha"
                ))),
                None
            ]
        );
        assert_eq!(rig.sent(), ["alpha"]);
    }

    #[tokio::test]
    async fn planned_chunks_require_fresh_admission() {
        let rig = Rig::answering("embed_single", false, Box::new(rig::vectors)).await;
        only_first_request(rig, &["alpha"]).await;
    }

    #[tokio::test]
    async fn bisected_requests_require_fresh_admission() {
        let rig = Rig::answering(
            "embed_a",
            false,
            Box::new(|_| {
                EmbeddingsReply::Status(
                    400,
                    r#"{"error":{"code":"context_length_exceeded"}}"#.into(),
                )
            }),
        )
        .await;
        only_first_request(rig, &["alpha", "beta"]).await;
    }

    #[tokio::test]
    async fn dropping_the_call_ends_its_http_request() {
        let (url, probe) = spawn_cancellation_probe();
        let rig = Rig::new("embed_a", false, Some(DIM), Provider::At(url)).await;
        let ports = rig.ports();
        let Declared::Usable { generation } = ports.pieces.declared().await.expect("declared")
        else {
            panic!("usable");
        };
        assert_eq!(
            ports.model.prepare(&generation).await.expect("prepare"),
            Prepared::Ready
        );
        let requests = ports.model.requests();

        // The provider's declared timeout is far past this bound, so only the
        // adapter's own timeout can end the call within it. That limit is long
        // enough for a slow machine to deliver the whole request to the probe
        // first: a shorter one can drop the call before the probe has read it.
        let answer = tokio::time::timeout(
            Duration::from_secs(10),
            ports
                .model
                .embed(&generation, vec!["hello".to_owned()], 2_000, &Permit(true)),
        )
        .await
        .expect("the adapter's timeout ended the call");

        assert!(
            matches!(
                &answer,
                Err(ModelFailure::Request { reason }) if reason.contains("did not answer in 2000 ms")
            ),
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
                .embed("another", vec!["hello".to_owned()], 300, &Permit(true))
                .await,
            Err(ModelFailure::OtherModel),
            "a generation it is not bound to sends nothing"
        );
        assert_eq!(requests.attempts(), 1);
    }
}
