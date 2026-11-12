//! An answer that settles its card reads that card, its question and the order of
//! the column it leaves, never the rest of the board. Card
//! speed-3-card-scoped-reads-2026-11-12.

#[path = "support/scoped_reads.rs"]
mod scoped_reads;
#[path = "support/seeded_board.rs"]
mod seeded_board;

use hylla_settings::SettingsDecision;
use hylla_work::DEVELOPER;
use hylla_work::settings_request::decide;
use scoped_reads::{SIZES, ask_settings, board, flat, rows_read, settled};
use seeded_board::{author, seed_in_bulk};

/// The person's decision on one request whose card sits in a 500-card column.
const DECIDE_ONE_REQUEST: u64 = 12;

#[tokio::test]
async fn a_decision_that_settles_its_card_reads_only_that_card() {
    let mut measured = Vec::new();
    for others in SIZES {
        let board = seed_in_bulk(&board(others)).await;
        let (card, question) = ask_settings(&board, "decide").await;
        let (decided, rows) = rows_read(
            &board.work,
            decide(
                &board.work,
                &board.settings,
                &question.id,
                &author(DEVELOPER),
                SettingsDecision::Approve,
                vec!["orch".to_owned()],
            ),
        )
        .await;
        let decided = decided.expect("decide");
        assert_eq!(decided.answer.body, "Approved. 1 change applied.");
        assert_eq!(decided.queue_push_failed, None);
        settled(&board, &card).await;
        measured.push((others, rows));
    }
    flat("decide one request", &measured, DECIDE_ONE_REQUEST);
}
