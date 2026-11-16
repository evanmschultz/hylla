//! `ask: false` on a create or a move puts a card into a column that asks the
//! developer without asking him: no question, no push. Whoever `to` names
//! still gets the card, and the card has not asked, so it asks once when it
//! later enters such a column with `ask` omitted. Pushes are counted at a
//! stand-in for Apple's host.

use super::super::tests::{channel_items, phone_server};
use super::*;

const ORCH: &str = "orchestrator";

/// The shipped board's first column that asks the person.
async fn asking_column() -> String {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .seed_default_board_delivery()
        .await
        .expect("delivery policy");
    hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .list()
        .iter()
        .find(|column| column.needs_human)
        .expect("a column asks the person")
        .name
        .clone()
}

fn new_card(key: &str, column: &str, to: &[&str], ask: Option<bool>) -> CardCreateParams {
    CardCreateParams {
        card_id: Some(key.to_owned()),
        author: ORCH.to_owned(),
        column: column.to_owned(),
        title: "Ship it?".to_owned(),
        body: "b".to_owned(),
        to: to.iter().map(|name| (*name).to_owned()).collect(),
        ask,
        ..CardCreateParams::default()
    }
}

fn move_to(key: &str, column: &str, ask: Option<bool>) -> CardMoveParams {
    CardMoveParams {
        card_key: key.to_owned(),
        author: ORCH.to_owned(),
        column: column.to_owned(),
        position: None,
        ask,
    }
}

async fn moved(server: &HyllaServer, key: &str, column: &str, ask: Option<bool>) -> CardMoveOutput {
    let out = server
        .run_card_move(move_to(key, column, ask))
        .await
        .expect("the move lands");
    assert_eq!(out.state.column, column, "the card is in the column");
    out
}

/// The person answers the question, as he does on his phone or in the app.
async fn answer(server: &HyllaServer, question_id: &str) {
    let work = server.work_graph().expect("work graph");
    let id = crate::tools::search::parse_node_id(question_id.to_owned());
    let question = work.node(&id).await.expect("the question");
    work.answer(
        &question,
        Author::new(hylla_work::DEVELOPER).expect("the person"),
        "done",
    )
    .await
    .expect("answered");
}

async fn questions(server: &HyllaServer) -> usize {
    server
        .work_graph()
        .expect("work graph")
        .nodes_of(WorkNodeKind::Question)
        .await
        .expect("questions")
        .len()
}

fn pushes(log: &hylla_test_support::apns_server::Log) -> usize {
    log.lock().expect("log").len()
}

/// A card made in the asking column with `ask: false` and two sessions named
/// raises no question and pushes nothing, and both sessions get the card.
/// The control, the same card with `ask` omitted, asks and pushes. Catches a
/// flag that also silences `to`, and a flag that is read but not obeyed.
#[tokio::test]
async fn a_card_made_with_ask_false_asks_nothing_and_still_reaches_everyone_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    for name in ["planner", "builder"] {
        orch.settings_db()
            .expect("settings")
            .board_identity_bind(name, &format!("u-{name}"))
            .await
            .expect("the session's serve bound its name");
    }
    let waiting = asking_column().await;

    let quiet = orch
        .run_card_create(new_card(
            "quiet",
            &waiting,
            &["planner", "builder"],
            Some(false),
        ))
        .await
        .expect("the card is made");
    assert!(quiet.needs_you.is_none(), "{:?}", quiet.needs_you);
    assert_eq!(questions(&orch).await, 0, "no question raised");
    assert_eq!(pushes(&log), 0, "nothing pushed");
    for name in ["planner", "builder"] {
        assert!(
            channel_items(&dir, name).await.contains(&quiet.node_id),
            "{name} gets the card"
        );
    }

    let asked = orch
        .run_card_create(new_card("loud", &waiting, &[], None))
        .await
        .expect("the control card is made")
        .needs_you
        .expect("control: with ask omitted the card asks");
    assert!(asked.raised, "control: a question is raised");
    assert_eq!(questions(&orch).await, 1, "control");
    assert_eq!(pushes(&log), 1, "control: a push is seen");
}

/// A card made with `ask: false` has not asked: moved out and back with `ask`
/// omitted it asks once, and after his answer it asks nothing again. Catches
/// a flag that marks the card as having asked.
#[tokio::test]
async fn a_card_made_with_ask_false_asks_once_when_it_later_enters_with_ask_omitted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    let waiting = asking_column().await;

    let quiet = orch
        .run_card_create(new_card("quiet", &waiting, &[], Some(false)))
        .await
        .expect("the card is made");
    assert!(quiet.needs_you.is_none(), "{:?}", quiet.needs_you);
    assert_eq!(questions(&orch).await, 0, "control: nothing asked yet");

    moved(&orch, "quiet", "backlog", None).await;
    let first = moved(&orch, "quiet", &waiting, None)
        .await
        .state
        .needs_you
        .expect("entering with ask omitted asks");
    assert!(first.raised, "it asks now");
    assert_eq!(questions(&orch).await, 1);
    assert_eq!(pushes(&log), 1);

    answer(&orch, &first.question_id).await;
    moved(&orch, "quiet", "backlog", None).await;
    let again = moved(&orch, "quiet", &waiting, None)
        .await
        .state
        .needs_you
        .expect("the entry reports its question");
    assert!(!again.raised, "it asked once");
    assert_eq!(again.question_id, first.question_id, "its own question");
    assert_eq!(questions(&orch).await, 1, "one question about the card");
    assert_eq!(pushes(&log), 1, "no second push");
}

/// A move into the asking column with `ask: false` lands and asks nothing, by
/// the single tool and by a batch item; the same card entering later with
/// `ask` omitted asks. `ask: true` is the same as omitted.
#[tokio::test]
async fn a_move_with_ask_false_enters_the_column_and_asks_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    let waiting = asking_column().await;
    orch.run_card_create(new_card("one", "backlog", &[], None))
        .await
        .expect("the card is made");

    let silent = moved(&orch, "one", &waiting, Some(false)).await;
    assert!(silent.state.needs_you.is_none(), "{:?}", silent.state);
    assert_eq!(questions(&orch).await, 0, "no question raised");
    assert_eq!(pushes(&log), 0, "nothing pushed");

    moved(&orch, "one", "backlog", None).await;
    let batch = orch
        .run_board_batch(BoardBatchParams {
            author: ORCH.to_owned(),
            items: vec![
                BoardBatchItem::Create {
                    card_key: Some("two".to_owned()),
                    column: waiting.clone(),
                    title: "Ship two?".to_owned(),
                    body: "b".to_owned(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                    parent_card_key: None,
                    to: Vec::new(),
                    links: Vec::new(),
                    ask: Some(false),
                },
                BoardBatchItem::Move {
                    card_key: "one".to_owned(),
                    column: waiting.clone(),
                    position: None,
                    ask: Some(false),
                },
            ],
        })
        .await
        .expect("the batch lands");
    for item in &batch.items {
        assert_eq!(item.status, BatchItemStatus::Landed, "{item:?}");
    }
    assert_eq!(questions(&orch).await, 0, "the batch raised no question");
    assert_eq!(pushes(&log), 0, "the batch pushed nothing");

    moved(&orch, "one", "backlog", None).await;
    let asked = moved(&orch, "one", &waiting, Some(true))
        .await
        .state
        .needs_you
        .expect("ask: true asks, as omitted does");
    assert!(asked.raised, "the card had not asked before");
    assert_eq!(questions(&orch).await, 1);
    assert_eq!(pushes(&log), 1);
}
