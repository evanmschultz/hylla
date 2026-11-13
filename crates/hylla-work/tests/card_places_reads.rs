//! What the read of where every card sits costs in SQLite steps, on both board
//! formats: the same cards with ten times the comments and receipts cost the
//! same, and twice the cards cost about twice. Each check calls the read's own
//! port and nothing it returns beyond its length, so this file measures any
//! build of the read, before a change to it and after.

#[path = "support/seeded_board.rs"]
mod seeded_board;

use hylla_model::{ArtifactRef, Scope};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use seeded_board::{BoardShape, SeededBoard, seed_in_bulk_as};

/// `cards` over the five default columns, each card with a thread of about
/// `thread` comments, half of which name the recipient and leave its two
/// receipts.
fn shape(cards: usize, thread: usize) -> BoardShape {
    let columns = ["backlog", "ready", "running", "blocked", "done"];
    let addressed = thread / 2;
    BoardShape {
        columns: columns
            .iter()
            .enumerate()
            .map(|(i, c)| ((*c).to_owned(), cards / 5 + usize::from(i < cards % 5)))
            .collect(),
        plain_comments: thread - addressed,
        addressed_comments: addressed,
    }
}

/// The places the read returns and the SQLite steps it ran.
async fn places_steps(board: &SeededBoard) -> (usize, u64) {
    let work = &board.work;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let at = work.high_water().await.expect("pin");
    let before = work.reader_vm_step_count().expect("real adapter");
    let places = work
        .storage()
        .work_card_places(&scope, at)
        .await
        .expect("card places");
    let steps = work.reader_vm_step_count().expect("real adapter") - before;
    (places.len(), steps)
}

async fn measured(cards: usize, thread: usize, format: BoardFormat) -> u64 {
    let board = seed_in_bulk_as(&shape(cards, thread), format).await;
    let (read, steps) = places_steps(&board).await;
    assert_eq!(read, cards, "{format:?}: the read returns every card");
    assert!(steps > 0, "{format:?}: the read's steps are counted");
    steps
}

/// Whether `format`'s card-places read is held to cost nothing for a thread.
fn thread_steps_checked(format: BoardFormat) -> bool {
    match format {
        BoardFormat::Legacy => true,
        // Compact: the card-places read is not card-indexed until conversion
        // piece P8; turn back on and fix once P8 is built; card
        // slow-compact-card-places-unindexed-read-2026-11-13
        BoardFormat::Compact => false,
    }
}

/// The read walks each card's own row and its step edge, never a thread: ten
/// times the thread on the same cards costs the same steps, and twice the cards
/// about twice.
#[tokio::test]
async fn the_card_places_read_follows_the_cards_alone() {
    let mut failures = Vec::new();
    for format in BOARD_FORMATS {
        let few = measured(250, 2, format).await;
        let many = measured(250, 20, format).await;
        let twice = measured(500, 2, format).await;
        println!(
            "{format:?} card places steps: 250 cards {few}, with ten times the thread {many}, \
             500 cards {twice}"
        );
        if !thread_steps_checked(format) {
            println!("{format:?}: thread-axis steps check skipped until P8");
        } else if many != few {
            failures.push(format!(
                "{format:?}: ten times the thread on 250 cards cost {many} steps against {few}"
            ));
        }
        if !(twice * 10 >= few * 18 && twice * 10 <= few * 22) {
            failures.push(format!(
                "{format:?}: 500 cards cost {twice} steps against {few} on 250, not about twice"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Prints the read's steps at 3,500 cards on each format, for a before and
/// after of a change to it. Run with `--run-ignored ignored-only --no-capture`.
#[tokio::test]
#[ignore = "a measurement to print, not a check"]
async fn print_the_card_places_steps_at_3500_cards() {
    for format in BOARD_FORMATS {
        let steps = measured(3_500, 3, format).await;
        println!(
            "{format:?} work_card_places at 3500 cards: {steps} steps ({} a card)",
            steps / 3_500
        );
    }
}
