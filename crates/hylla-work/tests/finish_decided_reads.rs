//! A serve start reads the settings decisions it has to finish, and only the rows
//! they name. With none to finish it reads nothing of the board; that cost is held
//! in `board_size_budget.rs`. Card speed-3-card-scoped-reads-2026-11-12.

#[path = "support/scoped_reads.rs"]
mod scoped_reads;
#[path = "support/seeded_board.rs"]
mod seeded_board;

use hylla_settings::SettingsDecision;
use hylla_work::DEVELOPER;
use hylla_work::settings_request::{decided_column, finish_decided};
use scoped_reads::{SIZES, ask_settings, board, changes_of, flat, rows_read, settled};
use seeded_board::{author, seed_in_bulk};

/// One recorded decision finished: its request, and what its answer writes.
const FINISH_ONE_DECISION: u64 = 13;

#[tokio::test]
async fn finishing_a_recorded_decision_reads_only_its_request() {
    let mut measured = Vec::new();
    for others in SIZES {
        let board = seed_in_bulk(&board(others)).await;
        let (card, question) = ask_settings(&board, "finish").await;
        board
            .settings
            .settings_request_decide(
                question.id.as_str(),
                SettingsDecision::Approve,
                &changes_of(&question),
            )
            .await
            .expect("record only");
        let (finished, rows) = rows_read(
            &board.work,
            finish_decided(&board.work, &board.settings, &author(DEVELOPER)),
        )
        .await;
        let finished = finished.expect("finish");
        assert_eq!(finished.answered, vec![question.id.clone()]);
        assert_eq!(finished.queue_push_failed, None);
        settled(&board, &card).await;
        measured.push((others, rows));
    }
    flat("finish one decision", &measured, FINISH_ONE_DECISION);
}

/// A decision on a request whose card was archived since it was asked: the card
/// is still on the board's rows, so the answer lands and moves it as on any
/// other card, the card stays archived, and nothing is left to finish.
#[tokio::test]
async fn a_recorded_decision_on_an_archived_card_is_finished() {
    let board = seed_in_bulk(&board(20)).await;
    let (card, question) = ask_settings(&board, "archived").await;
    let archived = board
        .work
        .archive_card(
            &board.work.node(&card.id).await.expect("card"),
            author(DEVELOPER),
        )
        .await
        .expect("archive");
    board
        .settings
        .settings_request_decide(
            question.id.as_str(),
            SettingsDecision::Approve,
            &changes_of(&question),
        )
        .await
        .expect("record only");
    let finished = finish_decided(&board.work, &board.settings, &author(DEVELOPER))
        .await
        .expect("finish");
    assert_eq!(finished.answered, vec![question.id.clone()]);
    let now = board.work.node(&card.id).await.expect("card");
    let done = decided_column(&board.settings).await.expect("declared");
    assert_eq!(now.column.as_deref(), Some(done.as_str()));
    assert!(now.archived, "the answer keeps the card archived");
    assert_ne!(now.uuid, archived.uuid);
    let again = finish_decided(&board.work, &board.settings, &author(DEVELOPER))
        .await
        .expect("finish again");
    assert!(again.answered.is_empty(), "{again:?}");
}

/// A decision on a request whose card, and the request with it, was deleted
/// since: nothing is pending on the board, so nothing is written.
#[tokio::test]
async fn a_recorded_decision_on_a_deleted_card_finishes_nothing() {
    let board = seed_in_bulk(&board(20)).await;
    let (card, question) = ask_settings(&board, "deleted").await;
    board
        .settings
        .settings_request_decide(
            question.id.as_str(),
            SettingsDecision::Approve,
            &changes_of(&question),
        )
        .await
        .expect("record only");
    board
        .work
        .delete_card(&board.work.node(&card.id).await.expect("card"))
        .await
        .expect("delete");
    let before = board.work.high_water().await.expect("mark");
    let finished = finish_decided(&board.work, &board.settings, &author(DEVELOPER))
        .await
        .expect("finish");
    assert!(finished.answered.is_empty(), "{finished:?}");
    assert_eq!(
        board.work.high_water().await.expect("mark"),
        before,
        "nothing written"
    );
}

/// A request asked and not yet decided is pending on the board, yet
/// `settings.db` holds no decision on it: nothing is finished or written.
#[tokio::test]
async fn an_undecided_request_finishes_nothing() {
    let board = seed_in_bulk(&board(20)).await;
    let (card, _question) = ask_settings(&board, "undecided").await;
    let before = board.work.high_water().await.expect("mark");
    let finished = finish_decided(&board.work, &board.settings, &author(DEVELOPER))
        .await
        .expect("finish");
    assert!(finished.answered.is_empty(), "{finished:?}");
    assert_eq!(board.work.high_water().await.expect("mark"), before);
    assert_eq!(
        board
            .work
            .node(&card.id)
            .await
            .expect("card")
            .column
            .as_deref(),
        Some(scoped_reads::WAITING)
    );
}
