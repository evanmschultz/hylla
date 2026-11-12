//! The access check a write's links pass reads the cards and entries they name,
//! never the board, and answers as a check on the whole board answers. Card
//! speed-3-card-scoped-reads-2026-11-12.

#[path = "support/scoped_reads.rs"]
mod scoped_reads;
#[path = "support/seeded_board.rs"]
mod seeded_board;

use std::collections::BTreeSet;

use hylla_work::{NewQuestion, Reader, Sight, Subject, WorkNodeKind};
use scoped_reads::{SIZES, board, flat, limits, rows_read};
use seeded_board::{author, seed_in_bulk};

/// A card, a comment, an answer and a card not there: the rows read are the
/// three cards they stand on.
const LINK_SIGHT: u64 = 3;

#[tokio::test]
async fn a_links_access_check_reads_only_what_they_name() {
    let mut measured = Vec::new();
    for others in SIZES {
        let board = seed_in_bulk(&board(others)).await;
        let work = &board.work;
        let private = &board.cards[4];
        assert_eq!(
            work.node(private).await.expect("card").column.as_deref(),
            Some("blocked")
        );
        let question = work
            .ask(
                private,
                NewQuestion {
                    key: "linked".to_owned(),
                    author: author("orch"),
                    title: "Which?".to_owned(),
                    body: "which?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits(),
                &[],
            )
            .await
            .expect("ask");
        let answer = work
            .answer(&question, author("developer"), "this")
            .await
            .expect("answer");
        let comment = work
            .id_for(WorkNodeKind::Comment, "seed-00001-p0")
            .expect("id");
        let gone = work.id_for(WorkNodeKind::Card, "no-such-card").expect("id");
        let open = board.cards[2].clone();
        let named = [
            Subject::Card(&open),
            Subject::Card(&gone),
            Subject::Entry(&comment),
            Subject::Entry(&answer.id),
        ];
        let at = work.high_water().await.expect("pin");
        let (narrow, rows) = rows_read(work, work.sight_head_at(&named, at)).await;
        let narrow = narrow.expect("narrow view");

        // Every answer the check gives on the narrow view is the one it gives on
        // the whole board, for a reader the private column hides from.
        let whole = work.head_at(at).await.expect("whole board");
        let agent = Sight::new(Reader::Agent, BTreeSet::from(["blocked".to_owned()]));
        let subjects = [
            Subject::Card(&open),
            Subject::Card(&gone),
            Subject::Entry(&comment),
            Subject::Entry(&answer.id),
            Subject::Card(private),
        ];
        let mut seen = Vec::new();
        for subject in subjects.iter().take(4) {
            let here = agent.sees_in(&narrow, None, *subject).expect("narrow");
            assert_eq!(
                here,
                agent.sees(&whole, None, *subject).expect("whole"),
                "{subject:?}"
            );
            seen.push(here);
        }
        assert_eq!(
            seen,
            [true, false, true, false],
            "the card not there and the answer on a private card are hidden"
        );
        assert!(!agent.sees(&whole, None, subjects[4]).expect("whole"));
        assert!(
            matches!(
                agent.sees_in(&narrow, None, subjects[4]),
                Err(hylla_work::WorkError::NotInSightView { .. })
            ),
            "a card the view was not read for is refused, never seen"
        );
        measured.push((others, rows));
    }
    flat("a links' access check", &measured, LINK_SIGHT);
}
