//! Which questions cover a terminal's wait reads the board's questions and what
//! hangs on those asked from that terminal, never the cards' threads. Card
//! speed-3-card-scoped-reads-2026-11-12.

#[path = "support/scoped_reads.rs"]
mod scoped_reads;
#[path = "support/seeded_board.rs"]
mod seeded_board;

use hylla_model::NodeId;
use hylla_work::{DEVELOPER, NewQuestion, ReceiptStage, WorkGraph, WorkNode};
use scoped_reads::{SIZES, board, flat, limits, rows_read};
use seeded_board::{author, seed_in_bulk};

/// One terminal's name, as a desktop session's shell names it.
const HERE: &str = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.7";
const THERE: &str = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.8";

/// Five questions on the board, four asked from [`HERE`]: the rows read are the
/// questions, and the receipts and cards of the two still open.
const QUESTIONS_COVERING: u64 = 10;

async fn ask(work: &WorkGraph, on: &NodeId, key: &str, terminal: &str) -> WorkNode {
    work.ask(
        on,
        NewQuestion {
            key: key.to_owned(),
            author: author("orch"),
            title: format!("question {key}"),
            body: "which?".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: Some(terminal.to_owned()),
        },
        &limits(),
        &[],
    )
    .await
    .expect("ask")
}

async fn pushed(work: &WorkGraph, question: &WorkNode) {
    work.record_receipt(&question.id, &author(DEVELOPER), ReceiptStage::Pushed)
        .await
        .expect("pushed");
}

#[tokio::test]
async fn which_questions_cover_a_terminal_reads_only_questions() {
    let mut measured = Vec::new();
    for others in SIZES {
        let board = seed_in_bulk(&board(others)).await;
        let work = &board.work;
        let covering = ask(work, &board.cards[1], "covering", HERE).await;
        pushed(work, &covering).await;
        let answered = ask(work, &board.cards[2], "answered", HERE).await;
        pushed(work, &answered).await;
        work.answer(&answered, author(DEVELOPER), "this way")
            .await
            .expect("answer");
        let archived = ask(work, &board.cards[3], "archived", HERE).await;
        pushed(work, &archived).await;
        work.archive_card(
            &work.node(&board.cards[3]).await.expect("card"),
            author(DEVELOPER),
        )
        .await
        .expect("archive");
        let there = ask(work, &board.cards[4], "there", THERE).await;
        pushed(work, &there).await;
        // Asked from here, and no push went out for it.
        ask(work, &board.cards[5], "silent", HERE).await;

        let (found, rows) = rows_read(work, work.questions_covering(HERE)).await;
        assert_eq!(found.expect("read"), vec![covering.id.clone()]);
        measured.push((others, rows));
    }
    flat(
        "questions covering a terminal",
        &measured,
        QUESTIONS_COVERING,
    );
}
