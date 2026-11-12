//! What the card-scoped read budgets share: the board they are measured on, the
//! row counter, and a settings request placed in a long column. Card
//! speed-3-card-scoped-reads-2026-11-12.
//!
//! Each budget is a ratchet, as in `board_size_budget.rs`: a count above it fails,
//! and so does one below it, asking for the budget to be lowered.

// Each test binary reaches a different part of this file.
#![allow(dead_code)]

use hylla_model::NodeId;
use hylla_settings::{SettingsChangeSet, SettingsDb};
use hylla_work::settings_request::decided_column;
use hylla_work::{
    AskedChange, DEVELOPER, NewQuestion, SettingsApproval, SettingsCall, WorkGraph, WorkLimits,
    WorkNode,
};

use super::seeded_board::{BoardShape, SeededBoard, author, cascade};

/// The column a settings request waits in, as the shipped board declares it.
pub const WAITING: &str = "waiting_on_human";
/// Cards already in [`WAITING`], so the request's card leaves a long column's order.
pub const WAITING_CARDS: usize = 500;
/// The two board sizes every read is measured on, in cards outside [`WAITING`].
pub const SIZES: [usize; 2] = [500, 3_500];

/// `others` cards over five columns, each with two plain comments and one
/// addressed comment its recipient has read, beside [`WAITING_CARDS`] waiting.
pub fn board(others: usize) -> BoardShape {
    let mut columns = vec![(WAITING.to_owned(), WAITING_CARDS)];
    let spread = ["backlog", "ready", "running", "blocked", "done"];
    columns.extend(
        spread
            .iter()
            .enumerate()
            .map(|(i, c)| ((*c).to_owned(), others / 5 + usize::from(i < others % 5))),
    );
    BoardShape {
        columns,
        plain_comments: 2,
        addressed_comments: 1,
    }
}

/// Payload rows the real adapter's reader decodes during `read`.
pub async fn rows_read<T>(
    work: &WorkGraph,
    read: impl std::future::Future<Output = T>,
) -> (T, u64) {
    let before = work.reader_payload_row_count().expect("real adapter");
    let out = read.await;
    (
        out,
        work.reader_payload_row_count().expect("real adapter") - before,
    )
}

/// What a read cost on each board size, held flat and to `budget`.
pub fn flat(what: &str, measured: &[(usize, u64)], budget: u64) {
    println!("{what}: {measured:?}");
    for &(others, rows) in measured {
        assert_eq!(
            rows, budget,
            "{what} read {rows} payload rows beside {others} other cards against a budget of \
             {budget}; every size reads {measured:?}"
        );
    }
}

pub fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// What an agent's write of `true` at `key` would change, made on a copy.
async fn asked_change(settings: &SettingsDb, key: &str) -> SettingsChangeSet {
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set(key, &serde_json::json!(true))
        .await
        .expect("write the copy");
    copy.changes().await.expect("compare")
}

/// A settings request on a new card the person placed in the middle of
/// [`WAITING`]'s order, so that order lists every card there: `(card, question)`.
pub async fn ask_settings(board: &SeededBoard, key: &str) -> (WorkNode, WorkNode) {
    let changes = asked_change(&board.settings, &format!("probe.{key}")).await;
    let columns = hylla_work::board_columns(&board.settings)
        .await
        .expect("columns");
    let card = board
        .work
        .create_card(
            hylla_work::NewCard {
                key: format!("card-{key}"),
                author: author("orch"),
                title: "Change setting: Probe".to_owned(),
                column: WAITING.to_owned(),
                body: "orch asks to change settings.".to_owned(),
                to: Vec::new(),
            },
            &columns.declared().expect("declared"),
        )
        .await
        .expect("card");
    let card = hylla_work::Board::new(&board.work, &board.settings)
        .place(&card, &author(DEVELOPER), WAITING, Some(WAITING_CARDS / 2))
        .await
        .expect("placed in its column's order");
    let order = waiting_order(&board.work).await;
    assert_eq!(
        order.get(WAITING_CARDS / 2),
        Some(&card.id),
        "where it was put"
    );
    assert_eq!(order.len(), WAITING_CARDS + 1, "among every card there");
    let question = board
        .work
        .ask_settings(
            &card.id,
            NewQuestion {
                key: key.to_owned(),
                author: author("orch"),
                title: "Approve changing Probe?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: Some("For the review.".to_owned()),
                calls: vec![SettingsCall {
                    tool: "hylla_settings_probe_set".to_owned(),
                    arguments: serde_json::json!({"on": true}),
                }],
                changes,
            },
            &limits(),
        )
        .await
        .expect("ask");
    (card, question)
}

/// The cards [`WAITING`]'s order lists now.
pub async fn waiting_order(work: &WorkGraph) -> Vec<NodeId> {
    let at = work.high_water().await.expect("pin");
    work.column_orders_head_at(&[WAITING.to_owned()], at)
        .await
        .expect("order rows")
        .order_node(WAITING)
        .expect("order row")
        .and_then(|order| order.order)
        .unwrap_or_default()
}

/// The card has left [`WAITING`] for the decided column, and its order with it.
pub async fn settled(board: &SeededBoard, card: &WorkNode) {
    let done = decided_column(&board.settings).await.expect("declared");
    let now = board.work.node(&card.id).await.expect("card");
    assert_eq!(now.column.as_deref(), Some(done.as_str()));
    assert_eq!(now.body, "Approved: 1 change applied.");
    let order = waiting_order(&board.work).await;
    assert!(
        !order.contains(&card.id),
        "the card left its column's order"
    );
    assert_eq!(order.len(), WAITING_CARDS, "and every other card stayed");
}

pub fn changes_of(question: &WorkNode) -> SettingsChangeSet {
    match &question.settings_approval {
        Some(SettingsApproval::Request { changes, .. }) => changes.clone(),
        other => panic!("not a request: {other:?}"),
    }
}
