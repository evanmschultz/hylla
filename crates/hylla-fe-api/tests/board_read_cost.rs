//! Selected-card hydration on the shared desktop and phone fe-api path.
//!
//! Direct fe-api calls do not prove IPC, phone transport or latency. The real
//! adapter counts payload rows, not compact facts, edges, SQLite VM work or settings.

#![cfg(feature = "work-board")]

#[path = "../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use hylla_fe_api::board_sync::kanban_board_since;
use hylla_fe_api::work_board::{kanban_card, kanban_card_now};
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};

fn rows(work: &WorkGraph) -> u64 {
    work.reader_payload_row_count()
        .expect("real SQLite payload observer")
}

/// Every board view on the desktop and the phone keeps up through this read
/// after each write. One comment on a large board must cost about one card
/// open, never the board: no other card's thread and no card's history.
#[tokio::test]
async fn a_poll_after_one_comment_reads_only_the_changed_cards_thread() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for column in big_board::SPREAD_COLUMNS
        .into_iter()
        .chain([big_board::MOVE_COLUMN])
    {
        settings
            .vocab_column_declare(column, 1000)
            .await
            .expect("column");
    }
    let first = kanban_board_since(
        work,
        &settings,
        None,
        &hylla_fe_api::KanbanBoardSinceRequest::default(),
    )
    .await
    .expect("whole answer");
    assert_eq!(first.since, 0);
    let target = fixture.seeded.newer.clone();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "poll-cost-comment".into(),
            author: Author::new("orch").expect("author"),
            body: "one more comment".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, target.clone())],
    )
    .await
    .expect("comment");
    let ask = hylla_fe_api::KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id.clone()),
        held: first.held.clone(),
    };
    let before = rows(work);
    let changes = kanban_board_since(work, &settings, None, &ask)
        .await
        .expect("changes");
    let poll_rows = rows(work) - before;
    assert_eq!(changes.since, first.at, "answered from the reader's copy");
    assert_eq!(changes.store_id, first.store_id);
    assert_eq!(
        changes
            .free_cards
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        [target.as_str()]
    );
    assert!(changes.cards.is_empty() && changes.removed.is_empty());
    assert_eq!(changes.open_count, first.open_count);

    let before = rows(work);
    kanban_card(work, target.as_str()).await.expect("card open");
    let open_rows = rows(work) - before;
    let before = rows(work);
    work.head().await.expect("broad-read positive control");
    let broad_rows = rows(work) - before;
    // The store id and the card's first version are the only reads a card
    // open does not make. An oracle for unrelated hydration, never a capacity limit.
    let budget = open_rows + 4;
    eprintln!("poll payload rows: poll={poll_rows} card_open={open_rows} broad={broad_rows}");
    assert!(
        broad_rows > big_board::COMMENTS as u64,
        "observer must detect a broad read"
    );
    assert!(
        poll_rows <= budget,
        "a poll after one comment hydrated {poll_rows} rows; budget={budget}"
    );
}

#[tokio::test]
async fn desktop_and_phone_card_open_reads_only_the_selected_thread() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for column in big_board::SPREAD_COLUMNS
        .into_iter()
        .chain([big_board::MOVE_COLUMN])
    {
        settings
            .vocab_column_declare(column, 1000)
            .await
            .expect("column");
    }
    let target = fixture.seeded.newer.to_string();
    // The first open builds the held board once; the opens measured below
    // find it warm, or move it forward by one write.
    let cold = kanban_card(work, &target).await.expect("cold card");
    let before = rows(work);
    let projected = kanban_card_now(work, &settings, &target)
        .await
        .expect("projected card");
    let projected_rows = rows(work) - before;
    let before = rows(work);
    let stored = kanban_card(work, &target).await.expect("stored card");
    let stored_rows = rows(work) - before;
    assert_eq!(cold, stored, "a warm open reads what the cold one did");

    let opened = projected.free_card.as_ref().expect("free card");
    assert!(projected.card.is_none());
    assert_eq!(opened.id, target);
    assert_eq!(opened.title, "move-newer");
    assert_eq!(opened.body, "body");
    assert_eq!(opened.column, big_board::MOVE_COLUMN);
    assert!(opened.thread_held);
    // Odd indices walk the cards; move-newer is card index two.
    let expected_comments = (5..big_board::COMMENTS)
        .step_by(2 * big_board::CARDS)
        .count();
    assert_eq!(opened.comments.len(), expected_comments);
    assert!(
        opened
            .comments
            .iter()
            .all(|c| c.body == "a comment of ordinary length")
    );
    assert_eq!(opened.questions.len(), 1);
    assert_eq!(opened.questions[0].answers.len(), 1);
    assert_eq!(opened.questions[0].body, "a question of ordinary length");
    assert_eq!(
        opened.questions[0].answers[0].body,
        "an answer of ordinary length"
    );
    assert_eq!(
        stored, projected,
        "without decisions both public paths agree"
    );

    // A comment on another card: the next open moves the held board forward
    // by that one write and reads no other thread.
    let other = fixture.seeded.older.clone();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "open-cost-comment".into(),
            author: Author::new("orch").expect("author"),
            body: "one more comment".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, other)],
    )
    .await
    .expect("comment");
    let before = rows(work);
    let moved = kanban_card(work, &target).await.expect("moved card");
    let moved_rows = rows(work) - before;
    // The commented card now sits above this one; the rest is unchanged.
    let unplaced = |read: &hylla_fe_api::KanbanCardRead| {
        let mut card = read.free_card.clone().expect("free card");
        card.position = None;
        card
    };
    assert_eq!(
        unplaced(&moved),
        unplaced(&stored),
        "another card's comment leaves this card as it was"
    );

    // The mark, plus the one written comment, its edge and its card. An
    // oracle for unrelated hydration, never a product capacity limit.
    let warm_budget = 4;
    let moved_budget = warm_budget + 4;
    let before = rows(work);
    let head = work.head().await.expect("broad-read positive control");
    let broad_rows = rows(work) - before;
    assert_eq!(head.ids_of(WorkNodeKind::Card).len(), big_board::CARDS);
    assert!(
        broad_rows > big_board::COMMENTS as u64,
        "observer must detect a broad read"
    );
    eprintln!(
        "card open payload rows: projected={projected_rows} stored={stored_rows} moved={moved_rows} broad={broad_rows}"
    );
    assert!(
        projected_rows <= warm_budget && stored_rows <= warm_budget,
        "a warm open hydrated projected={projected_rows}, stored={stored_rows}; budget={warm_budget}"
    );
    assert!(
        moved_rows <= moved_budget,
        "an open after one write hydrated {moved_rows} rows; budget={moved_budget}"
    );
}
