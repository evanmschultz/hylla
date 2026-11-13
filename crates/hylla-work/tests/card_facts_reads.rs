//! What the board's card-facts read costs in SQLite steps, on both board
//! formats. A read of one column, or of one named card, walks those cards and
//! their own thread items alone: receipts on the thread items, and the cards of
//! other columns, cost it nothing. Each check calls the read's own port and
//! nothing it returns beyond its length, so this file measures any build of the
//! read, before a change to it and after.

#[path = "support/seeded_board.rs"]
mod seeded_board;

use hylla_model::{ArtifactRef, Scope};
use hylla_storage::WorkCardSelection;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use seeded_board::{BoardShape, SeededBoard, seed_in_bulk_as};

/// The column every read below reads, and how many cards it holds.
const READ_COLUMN: &str = "backlog";
const READ_CARDS: usize = 50;

/// [`READ_CARDS`] in the read column and `others` in another, each card with
/// four comments. With `receipts` each comment names the recipient and holds
/// its two receipts; without, it names no one.
fn shape(others: usize, receipts: bool) -> BoardShape {
    let (plain_comments, addressed_comments) = if receipts { (0, 4) } else { (4, 0) };
    BoardShape {
        columns: vec![
            (READ_COLUMN.to_owned(), READ_CARDS),
            ("ready".to_owned(), others),
        ],
        plain_comments,
        addressed_comments,
    }
}

/// The cards `selection` reads on `board` and the SQLite steps it ran.
async fn facts_steps(board: &SeededBoard, selection: &WorkCardSelection) -> (usize, u64) {
    let work = &board.work;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let at = work.high_water().await.expect("pin");
    let before = work.reader_vm_step_count().expect("real adapter");
    let facts = work
        .storage()
        .work_card_facts_of(&scope, selection, at)
        .await
        .expect("card facts");
    let steps = work.reader_vm_step_count().expect("real adapter") - before;
    (facts.len(), steps)
}

/// The steps of a read of the column and of the first card, which is the
/// column's first, on `shape` in `format`.
async fn measured(shape: &BoardShape, format: BoardFormat) -> [u64; 2] {
    let board = seed_in_bulk_as(shape, format).await;
    let column = WorkCardSelection::Columns(vec![READ_COLUMN.to_owned()]);
    let named = WorkCardSelection::Ids(vec![board.cards[0].clone()]);
    let mut steps = [0; 2];
    for (slot, (selection, cards)) in [(column, READ_CARDS), (named, 1)].iter().enumerate() {
        let (read, cost) = facts_steps(&board, selection).await;
        assert_eq!(read, *cards, "{format:?}: the cards {selection:?} holds");
        assert!(cost > 0, "{format:?}: the read's steps are counted");
        steps[slot] = cost;
    }
    steps
}

/// The read seeks its cards and each card's `on` edges and answers through the
/// board read indexes, which both formats have: the same cards and threads
/// cost the same steps whether each thread item holds receipts or not, and
/// whether another column holds ten times the cards or not.
#[tokio::test]
async fn a_card_facts_read_costs_the_same_whatever_else_the_board_holds() {
    let mut failures = Vec::new();
    for format in BOARD_FORMATS {
        let base = measured(&shape(50, false), format).await;
        let receipts = measured(&shape(50, true), format).await;
        let crowded = measured(&shape(500, false), format).await;
        println!(
            "{format:?} card facts steps [column, named]: base {base:?}, with receipts on \
             every comment {receipts:?}, with ten times the other column {crowded:?}"
        );
        for (what, steps) in [
            ("receipts on every comment", receipts),
            ("ten times the other column's cards", crowded),
        ] {
            for (read, (cost, start)) in ["column", "named"].iter().zip(steps.iter().zip(base)) {
                if *cost != start {
                    failures.push(format!(
                        "{format:?}: the {read} read with {what} cost {cost} steps against {start}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
