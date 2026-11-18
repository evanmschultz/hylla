//! A card asks the developer about itself once. A card that comes back into a
//! column that asks him, after its own question was answered or while it is
//! still open, reports that question and asks and pushes nothing new. Pushes
//! are counted at a stand-in for Apple's host, so a second push is seen.

use super::super::tests::phone_server;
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

fn move_to(key: &str, column: &str) -> CardMoveParams {
    CardMoveParams {
        card_key: key.to_owned(),
        author: ORCH.to_owned(),
        column: column.to_owned(),
        position: None,
        ask: None,
    }
}

fn batch_move(key: &str, column: &str) -> BoardBatchItem {
    BoardBatchItem::Move {
        card_key: key.to_owned(),
        column: column.to_owned(),
        position: None,
        ask: None,
    }
}

async fn create(server: &HyllaServer, key: &str, column: &str) -> CardWriteOutput {
    server
        .run_card_create(CardCreateParams {
            card_id: Some(key.to_owned()),
            author: ORCH.to_owned(),
            column: column.to_owned(),
            title: "Ship it?".to_owned(),
            body: "b".to_owned(),
            ..CardCreateParams::default()
        })
        .await
        .expect("the card is made")
}

async fn move_in(server: &HyllaServer, key: &str, column: &str) -> NeedsYouOutput {
    server
        .run_card_move(move_to(key, column))
        .await
        .expect("the move lands")
        .state
        .needs_you
        .expect("entering the column reports its question")
}

async fn move_out(server: &HyllaServer, key: &str) {
    let out = server
        .run_card_move(move_to(key, "backlog"))
        .await
        .expect("the move out lands");
    assert!(out.state.needs_you.is_none(), "backlog asks nobody");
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

fn sent(asked: &NeedsYouOutput) -> bool {
    asked.notify.as_ref().map(|n| n.status) == Some(NotifyStatus::Sent)
}

/// The batch item at `index` landed as a move; its `needs_you`.
fn batch_needs_you(out: BatchOutput, index: usize) -> Option<NeedsYouOutput> {
    let item = out.items.into_iter().nth(index).expect("the item");
    assert_eq!(item.status, BatchItemStatus::Landed, "{item:?}");
    match item.result {
        Some(BatchItemResult::Moved(moved)) => moved.state.needs_you,
        other => panic!("not a move: {other:?}"),
    }
}

/// A card whose question was answered comes back into the column: it reports
/// that question, asks nothing new and pushes nothing. Catches a re-entry that
/// looks only for an open question and asks the answered one again.
#[tokio::test]
async fn an_answered_card_entering_again_asks_nothing_new() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    let waiting = asking_column().await;
    create(&orch, "again", "backlog").await;

    let first = move_in(&orch, "again", &waiting).await;
    assert!(first.raised, "the first entry asks");
    assert!(sent(&first), "the first entry pushes: {:?}", first.notify);
    assert_eq!(pushes(&log), 1, "control: a push is seen");

    answer(&orch, &first.question_id).await;
    move_out(&orch, "again").await;
    let again = move_in(&orch, "again", &waiting).await;

    assert!(!again.raised, "an answered card asks nothing new");
    assert_eq!(again.question_id, first.question_id, "its own question");
    assert!(again.notify.is_none(), "{:?}", again.notify);
    assert_eq!(questions(&orch).await, 1, "one question about the card");
    assert_eq!(pushes(&log), 1, "no second push");
}

/// The same through `hylla_board_batch`, whose move items reach the same move.
#[tokio::test]
async fn an_answered_card_entering_again_by_batch_asks_nothing_new() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    let waiting = asking_column().await;
    create(&orch, "again", "backlog").await;

    let entered = orch
        .run_board_batch(BoardBatchParams {
            author: ORCH.to_owned(),
            items: vec![batch_move("again", &waiting)],
        })
        .await
        .expect("the batch lands");
    let first = batch_needs_you(entered, 0).expect("the first entry asks");
    assert!(first.raised, "the first entry asks");
    assert_eq!(pushes(&log), 1, "control: a push is seen");

    answer(&orch, &first.question_id).await;
    let back = orch
        .run_board_batch(BoardBatchParams {
            author: ORCH.to_owned(),
            items: vec![
                batch_move("again", "backlog"),
                batch_move("again", &waiting),
            ],
        })
        .await
        .expect("the batch lands");
    let again = batch_needs_you(back, 1).expect("the entry reports its question");

    assert!(!again.raised, "an answered card asks nothing new");
    assert_eq!(again.question_id, first.question_id, "its own question");
    assert!(again.notify.is_none(), "{:?}", again.notify);
    assert_eq!(questions(&orch).await, 1, "one question about the card");
    assert_eq!(pushes(&log), 1, "no second push");
}

/// Control: a card never asked before asks once on entering; back again while
/// that question is open, it reports the same question and asks nothing new.
#[tokio::test]
async fn a_card_never_asked_asks_once_and_an_open_question_is_not_asked_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    let waiting = asking_column().await;
    create(&orch, "fresh", "backlog").await;
    assert_eq!(questions(&orch).await, 0, "control: nothing asked yet");

    let first = move_in(&orch, "fresh", &waiting).await;
    assert!(first.raised, "a card never asked asks");
    assert!(sent(&first), "{:?}", first.notify);
    assert_eq!(questions(&orch).await, 1);
    assert_eq!(pushes(&log), 1);

    move_out(&orch, "fresh").await;
    let again = move_in(&orch, "fresh", &waiting).await;
    assert!(!again.raised, "its question is still open");
    assert_eq!(again.question_id, first.question_id);
    assert!(again.notify.is_none(), "{:?}", again.notify);
    assert_eq!(questions(&orch).await, 1);
    assert_eq!(pushes(&log), 1, "no second push");
}

/// Control: a card made in the column asks there; answered, moved out and
/// back, it asks nothing new.
#[tokio::test]
async fn a_card_made_in_the_column_and_answered_asks_nothing_new_on_return() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (orch, log) = phone_server(&dir).await;
    let waiting = asking_column().await;

    let made = create(&orch, "made", &waiting).await;
    let first = made.needs_you.expect("a card made in the column asks");
    assert!(first.raised, "it asks");
    assert!(sent(&first), "{:?}", first.notify);
    assert_eq!(pushes(&log), 1);

    answer(&orch, &first.question_id).await;
    move_out(&orch, "made").await;
    let again = move_in(&orch, "made", &waiting).await;
    assert!(!again.raised, "an answered card asks nothing new");
    assert_eq!(again.question_id, first.question_id);
    assert!(again.notify.is_none(), "{:?}", again.notify);
    assert_eq!(questions(&orch).await, 1, "one question about the card");
    assert_eq!(pushes(&log), 1, "no second push");
}
