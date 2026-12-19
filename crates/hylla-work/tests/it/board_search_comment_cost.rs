//! Measure the same vector search on the same stored vectors, changing only
//! whether comments count. The larger pair runs in board_search_narrow_meaning.

use std::num::NonZeroUsize;
use std::time::Instant;

use hylla_test_support::board_format::BoardFormat;
use hylla_work::{BoardQuery, BoardSearch, BoardVectors, SearchSteps};

use super::board_search_model::{embedder, vector};
use super::board_search_narrow_meaning::{
    board_with_lines, cost, reply, store_change_line_vectors, store_pieces,
};
use super::seeded_board::cascade;

#[tokio::test]
async fn comment_payload_cost_small() {
    compare([25, 100]).await;
}

pub(super) async fn compare(sizes: [usize; 2]) {
    let text = "00042 ";
    let req = BoardSearch {
        query: Some(BoardQuery::Vector(text.to_owned())),
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let mut payloads = Vec::new();
    for cards in sizes {
        let board = board_with_lines(BoardFormat::Compact, cards).await;
        let work = &board.work;
        let settings = Some(&board.settings);
        let mut vectors = BoardVectors::open(work, &cascade(), embedder(), -1.0)
            .await
            .expect("vectors")
            .embedding_comments(true);
        let waiting = work
            .search_board_deciding(&req, Some(&vectors), settings)
            .await
            .expect("empty index");
        assert_eq!(waiting.report.not_embedded_yet, 3 * cards);
        let whole = work
            .search_board_whole_read_by_meaning(&req, Some(&vectors), settings)
            .await
            .expect("empty index whole");
        assert_eq!(reply(&waiting), reply(&whole));
        assert_eq!(store_pieces(work, &vectors, |_| true).await, 3 * cards);
        let lines = store_change_line_vectors(&vectors, &vector(text)).await;
        assert_eq!(lines.len(), cards);
        for comments in [false, true] {
            vectors = vectors.embedding_comments(comments);
            let timings = SearchSteps::default();
            let start = Instant::now();
            let (page, rows, steps) = cost(work, async {
                work.search_board_timed(&req, Some(&vectors), settings, &timings)
                    .await
                    .expect("narrow")
            })
            .await;
            let narrow = start.elapsed();
            let start = Instant::now();
            let (whole, whole_rows, whole_steps) = cost(work, async {
                work.search_board_whole_read_by_meaning(&req, Some(&vectors), settings)
                    .await
                    .expect("whole")
            })
            .await;
            println!(
                "{cards} comments={comments} rows/steps/ms narrow {rows}/{steps}/{:.3} whole {whole_rows}/{whole_steps}/{:.3}",
                narrow.as_secs_f64() * 1000.0,
                start.elapsed().as_secs_f64() * 1000.0
            );
            println!("{timings}");
            assert_eq!(reply(&page), reply(&whole));
            assert_eq!(page.report.not_embedded_yet, 0);
            assert_eq!(page.cards.len(), 20);
            assert!(
                page.cards
                    .iter()
                    .flat_map(|c| &c.reasons)
                    .all(|r| !lines.contains(&r.node))
            );
            payloads.push(rows);
        }
    }
    assert_eq!(payloads, [20; 4], "only returned cards need payloads");
}
