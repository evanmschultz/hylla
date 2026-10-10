//! The person's answer on a suspended run's card resumes the run, with the real `hylla serve` as
//! the agent's upstream. `hylla-fe-api`'s card-answer suite drives this same fixture over a
//! stand-in serve, because that crate cannot build the binary; this is where the stand-in meets
//! the real thing.

#[path = "../../hylla-fe-api/tests/support/card_run.rs"]
mod card_run;

use card_run::{AFTER, ANSWER, Fixture, GATED, HOUR_MS, RUN_ID, Upstream, suspended_with_question};
use hylla_workflow::EventEmitter;

#[tokio::test(flavor = "multi_thread")]
async fn a_card_answer_resumes_its_run_through_the_real_serve() {
    let fixture =
        Fixture::declare_over(HOUR_MS, Upstream::Hylla(env!("CARGO_BIN_EXE_hylla").into())).await;
    let (card, question) = suspended_with_question(&fixture, RUN_ID).await;

    let outcome = fixture
        .runner()
        .await
        .answer(&card, &question, ANSWER)
        .await
        .expect("the answer is accepted");
    assert_eq!(outcome.run_id.as_deref(), Some(RUN_ID));
    assert_eq!(outcome.step_key.as_deref(), Some(GATED));
    assert_eq!(outcome.run_status.as_deref(), Some("completed"));

    let log = EventEmitter::new(fixture.settings().await, 16)
        .events_after(None, Some(RUN_ID), None)
        .await
        .expect("read the run's event log");
    assert!(!log.truncated, "the run's log was drained");
    let resumed: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "human_gate_resumed")
        .collect();
    assert_eq!(resumed.len(), 1, "one answer event: {resumed:?}");
    assert_eq!(resumed[0].payload["answer"], ANSWER);
    let started: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "step_started" && e.step_key.as_deref() == Some(AFTER))
        .collect();
    assert_eq!(started.len(), 1, "the step after the gate ran once");
    assert_eq!(
        started[0].caused_by.as_ref(),
        Some(&resumed[0].id),
        "the resumed step names the answer as its cause"
    );
}
