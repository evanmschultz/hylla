//! The developer answers a question on a suspended run's card: the answer lands in the work graph
//! as the developer's, and the run waiting at that card's gate resumes on it.

#[path = "support/card_run.rs"]
mod card_run;

use card_run::{
    AFTER, AGENT, ANSWER, DEVELOPER, Fixture, GATED, HOUR_MS, RUN_ID, data_dir,
    racing_answer_landed, suspended_with_question,
};
use hylla_config::{
    Cascade, ConfigError, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORKFLOW_RUN_DEFAULTS_TOML,
    resolve_data_dirs,
};
use hylla_fe_api::card_answer::{CardAnswerError, CardAnswerRunner};
use hylla_fe_api::parse_node_id;
use hylla_runtime::work_projection::card_key;
use hylla_work::{Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkNodeKind};
use hylla_workflow::EventEmitter;

/// THE NAMED TEST. The developer answers the question on the suspended step's card: the answer
/// node exists as the developer's with its `answers` edge, the run completes, and the step after
/// the gate names the answer event as its cause. A second answer is refused as not waiting and
/// writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_writes_the_developers_answer_and_resumes_the_run_it_waits_on() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = suspended_with_question(&fixture, RUN_ID).await;

    let runner = fixture.runner().await;
    let outcome = runner
        .answer(&card, &question, ANSWER)
        .await
        .expect("the answer is accepted");
    assert_eq!(outcome.run_id, RUN_ID);
    assert_eq!(outcome.step_key, GATED);
    assert_eq!(outcome.run_status, "completed");

    let work = fixture.work().await;
    let answer_id = parse_node_id(&outcome.answer_id).expect("answer id");
    let answer = work.node(&answer_id).await.expect("the answer node exists");
    assert_eq!(answer.kind, WorkNodeKind::Answer);
    assert_eq!(answer.author.as_str(), DEVELOPER);
    assert_eq!(answer.body, ANSWER);
    let edges = work.edges_from(&answer_id).await.expect("answer edges");
    assert_eq!(
        edges
            .iter()
            .map(|e| (e.kind, e.to.as_str()))
            .collect::<Vec<_>>(),
        vec![(WorkEdgeKind::Answers, question.as_str())],
        "the answer reaches the card only through its question"
    );

    let log = EventEmitter::new(fixture.settings().await, 16)
        .events_after(None, Some(RUN_ID), None)
        .await
        .expect("read the run's event log");
    assert!(!log.truncated, "the run's log was drained");
    let answers: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "human_gate_resumed")
        .collect();
    assert_eq!(answers.len(), 1, "one answer event: {answers:?}");
    assert_eq!(answers[0].payload["answer"], ANSWER);
    let started: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "step_started" && e.step_key.as_deref() == Some(AFTER))
        .collect();
    assert_eq!(started.len(), 1, "the step after the gate ran once");
    assert_eq!(
        started[0].caused_by.as_ref(),
        Some(&answers[0].id),
        "the resumed step names the answer as its cause"
    );

    let answers_before = work
        .nodes_of(WorkNodeKind::Answer)
        .await
        .expect("answers")
        .len();
    let err = fixture
        .runner()
        .await
        .answer(&card, &question, "again")
        .await
        .expect_err("the gate was answered");
    assert!(
        matches!(
            &err,
            CardAnswerError::GateNotWaiting { run_id, step_key, state: "answered" }
                if run_id == RUN_ID && step_key == GATED
        ),
        "{err:?}"
    );
    assert_eq!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .len(),
        answers_before,
        "a refused answer wrote an answer node"
    );
}

/// Two answers racing one gate both pass the waiting check; the one whose write loses finds the
/// gate's answer already landed. That is the gate being answered, never a server fault.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_that_loses_the_race_for_a_gate_is_refused_as_answered() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = suspended_with_question(&fixture, RUN_ID).await;
    racing_answer_landed(&fixture, RUN_ID, &question).await;

    let err = fixture
        .runner()
        .await
        .answer(&card, &question, ANSWER)
        .await
        .expect_err("the racer took the gate");
    assert!(
        matches!(
            &err,
            CardAnswerError::GateNotWaiting { run_id, step_key, state: "answered" }
                if run_id == RUN_ID && step_key == GATED
        ),
        "{err:?}"
    );
}

/// A host whose cascade declares no policy root refuses the answer naming the key, and writes no
/// answer: the resume would fail on it after the answer had landed.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_without_a_declared_policy_root_is_refused_before_anything_is_written() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = suspended_with_question(&fixture, RUN_ID).await;

    let mut undeclared = Cascade::new();
    undeclared.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    undeclared.push(Layer::defaults(WORKFLOW_RUN_DEFAULTS_TOML).expect("shipped definition"));
    undeclared.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        data_dir(fixture.tmp.path())
            .to_str()
            .expect("utf8 tempdir")
            .to_owned(),
    ))));
    let runner = CardAnswerRunner::open(
        fixture.settings().await,
        fixture.audit().await,
        resolve_data_dirs(&undeclared, None).expect("data dirs resolve"),
        undeclared,
        Author::new(DEVELOPER).expect("author"),
    )
    .await
    .expect("opening needs no policy root");

    let err = runner
        .answer(&card, &question, ANSWER)
        .await
        .expect_err("no policy root is declared");
    assert!(
        matches!(&err, CardAnswerError::Config(e)
            if matches!(e.as_ref(), ConfigError::MissingPolicyRoot { key } if key == "lagom.policy_root")),
        "{err:?}"
    );
    assert!(
        err.to_string().contains("lagom.policy_root"),
        "the refusal names the key: {err}"
    );
    assert!(
        fixture
            .work()
            .await
            .nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty(),
        "a refused answer wrote an answer node"
    );
}

/// Past its declared deadline the gate belongs to its expiry action; the late answer is refused
/// and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_an_expired_gate() {
    let fixture = Fixture::declare(300).await;
    let (card, question) = suspended_with_question(&fixture, RUN_ID).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;

    let err = fixture
        .runner()
        .await
        .answer(&card, &question, ANSWER)
        .await
        .expect_err("the gate expired");
    assert!(
        matches!(&err, CardAnswerError::GateExpired { run_id, step_key, .. }
            if run_id == RUN_ID && step_key == GATED),
        "{err:?}"
    );
    assert!(
        fixture
            .work()
            .await
            .nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty()
    );
}

/// A card whose step has no gate is not waiting on anyone.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_a_question_on_a_step_with_no_gate() {
    let fixture = Fixture::declare(HOUR_MS).await;
    suspended_with_question(&fixture, RUN_ID).await;
    let work = fixture.work().await;
    let run = work.id_for(WorkNodeKind::Run, RUN_ID).expect("run id");
    let card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: card_key(RUN_ID, AFTER),
                author: Author::new("card-answer-runner").expect("author"),
                body: "backlog".to_owned(),
            },
            &[(WorkEdgeKind::StepOf, run)],
        )
        .await
        .expect("the ungated step's card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-ungated".to_owned(),
                author: Author::new(AGENT).expect("author"),
                body: "anyone?".to_owned(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("a question on it");

    let err = fixture
        .runner()
        .await
        .answer(card.id.as_str(), question.id.as_str(), ANSWER)
        .await
        .expect_err("no gate waits on that step");
    assert!(
        matches!(&err, CardAnswerError::GateNotWaiting { step_key, state: "absent", .. }
            if step_key == AFTER),
        "{err:?}"
    );
}

/// A board card tied to no run has no gate to resume: refused by name, nothing written.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_a_card_tied_to_no_run() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let work = fixture.work().await;
    let author = || Author::new("orchestrator").expect("author");
    let card = work
        .create_card(
            NewCard {
                key: "free".to_owned(),
                author: author(),
                title: "free card".to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("free card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-free".to_owned(),
                author: author(),
                body: "which?".to_owned(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("a question on it");

    let err = fixture
        .runner()
        .await
        .answer(card.id.as_str(), question.id.as_str(), ANSWER)
        .await
        .expect_err("no run behind the card");
    assert!(
        matches!(&err, CardAnswerError::NoRun { card_id } if card_id == card.id.as_str()),
        "{err:?}"
    );
    assert!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty()
    );
}

/// An id that names no card, or a question that is not on the named card, is refused by name.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_an_unknown_card_and_a_question_on_another_card() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = suspended_with_question(&fixture, RUN_ID).await;
    let runner = fixture.runner().await;

    let unknown = "hylla.work@main/card/no-such-card";
    let err = runner
        .answer(unknown, &question, ANSWER)
        .await
        .expect_err("no such card");
    assert!(
        matches!(&err, CardAnswerError::UnknownCard { card_id } if card_id == unknown),
        "{err:?}"
    );

    let err = runner
        .answer(&question, &question, ANSWER)
        .await
        .expect_err("a question is not a card");
    assert!(
        matches!(&err, CardAnswerError::UnknownCard { .. }),
        "{err:?}"
    );

    let work = fixture.work().await;
    let other = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-elsewhere".to_owned(),
                author: Author::new(AGENT).expect("author"),
                body: "unattached".to_owned(),
            },
            &[],
        )
        .await
        .expect("a question on no card");
    let err = runner
        .answer(&card, other.id.as_str(), ANSWER)
        .await
        .expect_err("not this card's question");
    assert!(
        matches!(&err, CardAnswerError::QuestionNotOnCard { question_id, card_id }
            if question_id == other.id.as_str() && card_id == &card),
        "{err:?}"
    );
    assert!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty()
    );
}
