//! Selected-card hydration on the shared desktop and phone fe-api path.
//!
//! Direct fe-api calls measure backend poll latency, not IPC or phone transport.
//! The real adapter counts payload rows, mapped edge rows and compact card facts.
//! These row bounds do not measure settings reads or all SQLite VM work.

#![cfg(feature = "work-board")]

#[path = "../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use hylla_fe_api::board_sync::kanban_board_since;
use hylla_fe_api::work_board::{kanban_card, kanban_card_now};
use hylla_fe_api::{KanbanBoardChanges, KanbanBoardSinceRequest};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use std::time::Instant;

fn rows(work: &WorkGraph) -> u64 {
    work.reader_payload_row_count()
        .expect("real SQLite payload observer")
}

fn edges(work: &WorkGraph) -> u64 {
    work.reader_edge_row_count()
        .expect("real SQLite edge observer")
}

/// Every column the fixture spreads its cards over, declared as the app holds them.
async fn board_settings() -> SettingsDb {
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
    settings
}

/// A whole answer, then one comment on `target`: the whole answer, and the request
/// of the poll that follows it.
async fn one_comment_after_a_whole_answer(
    work: &WorkGraph,
    settings: &SettingsDb,
    target: &NodeId,
) -> (KanbanBoardChanges, KanbanBoardSinceRequest) {
    // Keep baseline counters separate from the measured poll.
    let diagnostics = work
        .read_diagnostics()
        .expect("real SQLite read diagnostics");
    diagnostics.enable(true);
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;
    let captured_before = diagnostics.total(ReadEvent::MetadataReceipt);
    let conversions_before = diagnostics.total(ReadEvent::ReceiptConversion);
    let lookups_before = diagnostics.total(ReadEvent::ReceiptsOfCall);
    let baseline_started = Instant::now();
    let first = kanban_board_since(work, settings, None, &KanbanBoardSinceRequest::default())
        .await
        .expect("whole answer");
    diagnostics.enable(false);
    let captured = diagnostics.total(ReadEvent::MetadataReceipt) - captured_before;
    let conversions = diagnostics.total(ReadEvent::ReceiptConversion) - conversions_before;
    let lookups = diagnostics.total(ReadEvent::ReceiptsOfCall) - lookups_before;
    assert!(
        captured >= big_board::RECEIPTS as u64,
        "large receipt control"
    );
    assert!(
        lookups >= big_board::COMMENTS as u64,
        "whole-board lookup control"
    );
    // Allow repeated projections of matching rows, but not a full capture per item.
    let conversion_budget = 8 * captured + lookups;
    assert!(
        conversions <= conversion_budget,
        "whole answer converted {conversions} receipts for {lookups} item lookups and {captured} captured rows; budget={conversion_budget}"
    );
    eprintln!(
        "poll preparation: baseline={:?}",
        baseline_started.elapsed()
    );
    assert_eq!(first.since, 0);
    let write_started = Instant::now();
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
    eprintln!(
        "poll preparation: comment_write={:?}",
        write_started.elapsed()
    );
    let ask = KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id.clone()),
        held: first.held.clone(),
    };
    (first, ask)
}

/// Every board view on the desktop and the phone keeps up through this read
/// after each write. One comment on a large board must cost about one card
/// open, never the board: no other card's thread and no card's history.
#[tokio::test]
async fn a_poll_after_one_comment_reads_only_the_changed_cards_thread() {
    let total_started = Instant::now();
    let fixture_started = Instant::now();
    let fixture = big_board::settled_board().await;
    eprintln!(
        "poll payload timing: fixture={:?}",
        fixture_started.elapsed()
    );
    let preparation_started = Instant::now();
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.clone();
    let (first, ask) = one_comment_after_a_whole_answer(work, &settings, &target).await;
    eprintln!(
        "poll payload timing: preparation={:?}",
        preparation_started.elapsed()
    );
    let before = rows(work);
    let poll_started = Instant::now();
    let changes = kanban_board_since(work, &settings, None, &ask)
        .await
        .expect("changes");
    let poll_elapsed = poll_started.elapsed();
    let poll_rows = rows(work) - before;
    eprintln!("poll payload timing: kanban_board_since={poll_elapsed:?}");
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

    let controls_started = Instant::now();
    let before = rows(work);
    kanban_card(work, target.as_str()).await.expect("card open");
    let open_rows = rows(work) - before;
    let before = rows(work);
    work.head().await.expect("broad-read positive control");
    let broad_rows = rows(work) - before;
    eprintln!(
        "poll payload timing: control_reads={:?}",
        controls_started.elapsed()
    );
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
    eprintln!("poll payload timing: total={:?}", total_started.elapsed());
}

/// Finding which cards changed must not walk the board's edges: a poll after one
/// comment maps about the edges one card open maps, never every card's files and
/// receipts.
#[tokio::test]
async fn a_poll_after_one_comment_maps_no_board_wide_edges() {
    let total_started = Instant::now();
    let fixture_started = Instant::now();
    let fixture = big_board::settled_board().await;
    eprintln!("poll edge timing: fixture={:?}", fixture_started.elapsed());
    let preparation_started = Instant::now();
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.clone();
    let (_first, ask) = one_comment_after_a_whole_answer(work, &settings, &target).await;
    eprintln!(
        "poll edge timing: preparation={:?}",
        preparation_started.elapsed()
    );

    let diagnostics = work
        .read_diagnostics()
        .expect("real SQLite read diagnostics");
    diagnostics.enable(true);
    eprintln!(
        "poll edge start: held_items={} held_cards={}",
        ask.held.receipt_items.len(),
        ask.held.receipt_cards.len()
    );
    let before = edges(work);
    let poll_started = Instant::now();
    let changes = kanban_board_since(work, &settings, None, &ask)
        .await
        .expect("changes");
    let poll_elapsed = poll_started.elapsed();
    diagnostics.enable(false);
    let poll_edges = edges(work) - before;
    eprintln!("poll edge timing: kanban_board_since={poll_elapsed:?}");
    // Row counts cannot see repeated scope-only SQLite index walks. Leave ample
    // scheduling headroom while keeping an incremental poll below a whole-board wait.
    assert!(
        poll_elapsed < std::time::Duration::from_secs(2),
        "one-comment incremental poll exceeded the 2s backend tripwire: {poll_elapsed:?}"
    );
    assert_eq!(
        changes
            .free_cards
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        [target.as_str()],
        "the poll still finds the changed card"
    );

    let controls_started = Instant::now();
    let before = edges(work);
    kanban_card(work, target.as_str()).await.expect("card open");
    let open_edges = edges(work) - before;
    let before = edges(work);
    work.head().await.expect("broad-read positive control");
    let broad_edges = edges(work) - before;
    eprintln!(
        "poll edge timing: control_reads={:?}",
        controls_started.elapsed()
    );
    // The poll's own pending-request and decision reads, which a card open does not
    // make. An oracle for board-wide walks, never a capacity limit.
    let budget = open_edges + 16;
    eprintln!("poll edge rows: poll={poll_edges} card_open={open_edges} broad={broad_edges}");
    assert!(
        broad_edges >= big_board::COMMENTS as u64,
        "observer must detect a broad edge read"
    );
    assert!(
        poll_edges <= budget,
        "a poll after one comment mapped {poll_edges} edges; budget={budget}"
    );
    eprintln!("poll edge timing: total={:?}", total_started.elapsed());
}

#[tokio::test]
async fn selected_card_detail_does_not_compute_column_position() {
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;

    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.card.to_string();
    let baseline = kanban_card_now(work, &settings, &target)
        .await
        .expect("selected card baseline");
    let diagnostics = work.read_diagnostics().expect("real SQLite diagnostics");
    diagnostics.enable(true);
    let before = diagnostics.total(ReadEvent::CardFactsRow);
    let projected = kanban_card_now(work, &settings, &target)
        .await
        .expect("selected card");
    let detail_rows = diagnostics.total(ReadEvent::CardFactsRow) - before;
    diagnostics.enable(false);
    assert_eq!(
        projected, baseline,
        "retain the whole selected-card projection"
    );
    let opened = projected.free_card.as_ref().expect("free card");
    assert_eq!(opened.id, target);
    assert_eq!(
        opened.position, None,
        "place belongs to the board header, not detail"
    );
    assert_eq!(
        detail_rows, 1,
        "selected card mapped {detail_rows} facts instead of its own one"
    );
}

#[tokio::test]
async fn desktop_and_phone_card_open_reads_only_the_selected_thread() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.to_string();
    let before = rows(work);
    let projected = kanban_card_now(work, &settings, &target)
        .await
        .expect("projected card");
    let projected_rows = rows(work) - before;
    let before = rows(work);
    let stored = kanban_card(work, &target).await.expect("stored card");
    let stored_rows = rows(work) - before;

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

    // This fixture allows two reads per target item plus its possible two receipt
    // rows. It is an oracle for unrelated hydration, never a product capacity limit.
    let target_items = 1 + expected_comments + 2;
    let budget = (2 * target_items + 4 * expected_comments) as u64;
    let before = rows(work);
    let head = work.head().await.expect("broad-read positive control");
    let broad_rows = rows(work) - before;
    assert_eq!(head.ids_of(WorkNodeKind::Card).len(), big_board::CARDS);
    assert!(
        broad_rows > big_board::COMMENTS as u64,
        "observer must detect a broad read"
    );
    eprintln!(
        "card open payload rows: projected={projected_rows} stored={stored_rows} budget={budget} broad={broad_rows}"
    );
    assert!(
        projected_rows <= budget && stored_rows <= budget,
        "selected card hydrated projected={projected_rows}, stored={stored_rows}; budget={budget}"
    );
}
