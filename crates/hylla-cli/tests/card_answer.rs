//! The developer answers a question on a suspended run's card: the answer lands in the work graph
//! as the developer's, and the run waiting at that card's gate resumes on it, its agent reaching
//! the real `hylla serve`.

#[path = "support/card_run.rs"]
mod card_run;

use card_run::{
    AFTER, AGENT, ANSWER, DEVELOPER, Fixture, GATED, HOUR_MS, RUN_ID, data_dir,
    racing_answer_landed, suspended_with_question,
};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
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
    assert_eq!(outcome.run_id.as_deref(), Some(RUN_ID));
    assert_eq!(outcome.step_key.as_deref(), Some(GATED));
    assert_eq!(outcome.run_status.as_deref(), Some("completed"));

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
                to: Vec::new(),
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
                to: Vec::new(),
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

/// A board card in a column with one question on it, as an agent leaves it for the developer.
async fn board_card_with_question(work: &hylla_work::WorkGraph, key: &str) -> (String, String) {
    let author = || Author::new("orchestrator").expect("author");
    let card = work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author: author(),
                title: "free card".to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("board card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: format!("q-{key}"),
                author: author(),
                body: "which?".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("a question on it");
    (card.id.as_str().to_owned(), question.id.as_str().to_owned())
}

/// A board card has no run: the answer lands as the developer's, joined to its question, and the
/// outcome names no run. A second answer is refused as already answered and writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_on_a_board_card_records_the_developers_answer() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let work = fixture.work().await;
    let (card, question) = board_card_with_question(&work, "free").await;
    let runner = fixture.runner().await;

    let outcome = runner
        .answer(&card, &question, ANSWER)
        .await
        .expect("a board question takes the developer's answer");
    assert_eq!(
        (outcome.run_id, outcome.step_key, outcome.run_status),
        (None, None, None),
        "a board answer resumes no run"
    );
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
    );

    let err = runner
        .answer(&card, &question, "again")
        .await
        .expect_err("the question has its answer");
    assert!(
        matches!(&err, CardAnswerError::AlreadyAnswered { question_id } if question_id == &question),
        "{err:?}"
    );
    let err = runner
        .answer(&card, &question, "   ")
        .await
        .expect_err("blank");
    assert!(matches!(err, CardAnswerError::EmptyAnswer), "{err:?}");
    let unknown = "hylla.work@main/question/no-such-question";
    let err = runner
        .answer(&card, unknown, ANSWER)
        .await
        .expect_err("no such question");
    assert!(
        matches!(&err, CardAnswerError::UnknownQuestion { question_id } if question_id == unknown),
        "{err:?}"
    );
    assert_eq!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .len(),
        1,
        "a refused answer wrote an answer node"
    );
}

/// Files sent with an answer hang on the answer as references; a file that cannot be attached is
/// refused before the answer is written, so no answer lands without the files it was sent with.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_with_files_attaches_them_or_writes_nothing() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture
        .settings()
        .await
        .seed_default_attachment_limits()
        .await
        .expect("limits");
    let work = fixture.work().await;
    let (card, question) = board_card_with_question(&work, "files").await;
    let runner = fixture.runner().await;
    let files = tempfile::tempdir().expect("files");
    let shot = files.path().join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nanswer").expect("shot");
    let shot = shot.to_str().expect("utf8").to_owned();

    let err = runner
        .answer_with_files(
            &card,
            &question,
            ANSWER,
            vec![
                shot.clone(),
                files.path().join("gone.png").display().to_string(),
            ],
            Some(vec!["orchestrator".to_owned()]),
        )
        .await
        .expect_err("one file is missing");
    assert!(matches!(err, CardAnswerError::Attachment(_)), "{err:?}");
    assert!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty(),
        "a refused file wrote an answer"
    );

    let outcome = runner
        .answer_with_files(
            &card,
            &question,
            ANSWER,
            vec![shot],
            Some(vec!["orchestrator".to_owned()]),
        )
        .await
        .expect("answered with the file");
    let answer_id = parse_node_id(&outcome.answer_id).expect("answer id");
    let head = work.head().await.expect("head");
    let attached = head.attachments_of(&answer_id).expect("attachments");
    assert_eq!(attached.len(), 1);
    let file = attached[0].attachment.as_ref().expect("a file");
    assert_eq!(file.file_name(), "shot.png");
    assert_eq!(attached[0].author.as_str(), DEVELOPER);
    // The person chose the file they sent, so it opens with no question
    // (DL-534 item 1).
    assert_eq!(
        fixture
            .settings()
            .await
            .file_trust_check(file.path(), file.sha256())
            .await
            .expect("trust"),
        hylla_settings::FileTrust::Trusted
    );
}

/// An answer goes to exactly the names picked: the asker and a declared default may both be
/// picked, and the answer keeps them. No one, a repeat, the developer themself, or a name nobody
/// can pick is refused before the answer is written.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_goes_to_exactly_the_names_picked() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture
        .settings()
        .await
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned()],
        })
        .await
        .expect("recipients");
    let work = fixture.work().await;
    let (card, question) = board_card_with_question(&work, "to").await;
    let runner = fixture.runner().await;
    let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

    for (to, refused) in [
        (names(&[]), "Pick who gets this."),
        (
            names(&["planner", "planner"]),
            "planner is picked twice. Remove one.",
        ),
        (
            names(&[DEVELOPER]),
            "You cannot send this to yourself. Remove developer.",
        ),
        (
            names(&["stranger"]),
            "No one here is called stranger. Pick from the list.",
        ),
    ] {
        let err = runner
            .answer_with_files(&card, &question, ANSWER, Vec::new(), Some(to.clone()))
            .await
            .expect_err("refused");
        let CardAnswerError::Recipients(inner) = &err else {
            panic!("{to:?}: {err:?}");
        };
        assert_eq!(
            hylla_fe_api::card_write::recipient_refusal(inner).error,
            refused,
            "{to:?}"
        );
    }
    assert!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty(),
        "a refused answer was written"
    );

    let outcome = runner
        .answer_with_files(
            &card,
            &question,
            ANSWER,
            Vec::new(),
            Some(names(&["orchestrator", "planner"])),
        )
        .await
        .expect("the asker and a default may both be picked");
    let answer = work
        .node(&parse_node_id(&outcome.answer_id).expect("answer id"))
        .await
        .expect("the answer");
    assert_eq!(answer.to, names(&["orchestrator", "planner"]));
    assert!(answer.sent_at.is_some());
}

/// A client built before `to` existed sends none. Its answer goes where the reply box sends one
/// untouched: whoever asked, then the declared defaults, each once and never the developer.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_that_names_no_one_goes_to_the_asker_and_the_defaults() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture
        .settings()
        .await
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec![
                "planner".to_owned(),
                "orchestrator".to_owned(),
                DEVELOPER.to_owned(),
            ],
        })
        .await
        .expect("recipients");
    let work = fixture.work().await;
    let (card, question) = board_card_with_question(&work, "old").await;
    let request: hylla_fe_api::CardAnswerRequest = serde_json::from_value(serde_json::json!({
        "card_id": card, "question_id": question, "text": ANSWER,
    }))
    .expect("an answer with no `to` decodes");

    let outcome = fixture
        .runner()
        .await
        .answer_with_files(
            &request.card_id,
            &request.question_id,
            &request.text,
            request.attachments,
            request.to,
        )
        .await
        .expect("an old client's answer is written");
    let answer = work
        .node(&parse_node_id(&outcome.answer_id).expect("answer id"))
        .await
        .expect("the answer");
    assert_eq!(answer.to, ["orchestrator", "planner"]);
}

/// An archived card's questions still take a reply, and the reply may go to whoever asked: the
/// card's writers are read from its thread, which archiving keeps, not from the board it left.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_on_an_archived_card_goes_to_whoever_asked() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let work = fixture.work().await;
    let (card, question) = board_card_with_question(&work, "archived").await;
    let card_node = work
        .node(&parse_node_id(&card).expect("card id"))
        .await
        .expect("the card");
    work.archive_card(&card_node, Author::new("orchestrator").expect("author"))
        .await
        .expect("archived");
    let outcome = fixture
        .runner()
        .await
        .answer_with_files(
            &card,
            &question,
            ANSWER,
            Vec::new(),
            Some(vec!["orchestrator".to_owned()]),
        )
        .await
        .expect("an archived card's question takes a reply to its asker");
    let answer = work
        .node(&parse_node_id(&outcome.answer_id).expect("answer id"))
        .await
        .expect("the answer");
    assert_eq!(answer.to, ["orchestrator"]);
}

/// A board answer resumes nothing, so a host declaring no run bounds still takes it.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_on_a_board_card_needs_no_run_declaration() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = board_card_with_question(&fixture.work().await, "free").await;
    let mut undeclared = Cascade::new();
    undeclared.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    undeclared.push(
        Layer::defaults(hylla_config::shipped::BOARD_WRITE_EMBEDDINGS_DEFAULTS_TOML)
            .expect("board write bounds"),
    );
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
        fixture.program.clone(),
    )
    .await
    .expect("opening needs no run declaration");

    let outcome = runner
        .answer(&card, &question, ANSWER)
        .await
        .expect("no run declaration is needed");
    assert_eq!(outcome.run_id, None);
    assert!(outcome.embedding.is_none(), "embeddings are off");
}

#[tokio::test(flavor = "multi_thread")]
async fn board_answer_keeps_the_saved_answer_and_reports_a_missing_embedding_route() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let work = fixture.work().await;
    let (card, question) = board_card_with_question(&work, "embedding-failure").await;
    fixture
        .settings()
        .await
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("missing_board_model".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("enable declared slot");
    let outcome = fixture
        .runner()
        .await
        .answer(&card, &question, ANSWER)
        .await
        .expect("embedding failure must not refuse the saved answer");
    let saved = work
        .node(&parse_node_id(&outcome.answer_id).expect("answer id"))
        .await
        .expect("saved answer");
    assert_eq!(saved.body, ANSWER);
    let embedding = outcome
        .embedding
        .expect("reply must report the failed attempt");
    assert_eq!(embedding.node_id, outcome.answer_id);
    assert!(embedding.failure.is_some(), "missing route cannot be ready");
    let settings = fixture.settings().await;
    let attached = work
        .with_board_write_embeddings(settings.clone(), card_run::cascade(fixture.tmp.path()))
        .expect("write runtime");
    let read = hylla_fe_api::work_board::kanban_card_now(&attached, &settings, &card)
        .await
        .expect("persistent card warning");
    assert!(
        read.embedding_warnings
            .iter()
            .any(|report| report.node_id == outcome.answer_id),
        "saved answer warning must survive a fresh card read"
    );
    let before = hylla_fe_api::work_board::kanban_board_mark(&attached, &settings)
        .await
        .expect("warning mark");
    let revision = settings
        .setting_get("board.write_embedding_revision")
        .await
        .expect("revision")
        .expect("recorded revision");
    assert_eq!(
        before.embedding_revision.as_deref(),
        revision.value.as_str()
    );
    settings
        .setting_set(
            "board.write_embedding_revision",
            &serde_json::json!("repair-control"),
        )
        .await
        .expect("change only the status revision");
    let after = hylla_fe_api::work_board::kanban_board_mark(&attached, &settings)
        .await
        .expect("changed mark");
    assert_ne!(
        before.mark, after.mark,
        "status-only change must reach the board poll"
    );
    assert_eq!(after.embedding_revision.as_deref(), Some("repair-control"));
    settings
        .setting_set("board.write_embedding_revision", &serde_json::json!(17))
        .await
        .expect("malformed revision fixture");
    assert!(
        hylla_fe_api::work_board::kanban_board_mark(&attached, &settings)
            .await
            .is_err(),
        "malformed status revision must not silently hide invalidation"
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
                to: Vec::new(),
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
