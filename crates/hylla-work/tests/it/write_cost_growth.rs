//! MEASURE: what one plain card write and one plain comment write cost as a
//! board grows. It prints numbers and judges nothing, because wall time moves
//! with machine load. Each test is ignored and run by name.
//!
//! The loop is the real `WorkGraph` on a fresh file-backed `work.db`: a card,
//! then a comment on it, 2,100 times. The 50 pairs ending at 300, 1,200 and
//! 2,100 are timed, cards and comments apart, so a cost that grows with the
//! board shows as a window that costs more than the one before it. One board
//! puts every card in one column; the other spreads them over 64. A card
//! write lands a new version of its column's node, so the two boards differ
//! only in how much history that node gathers. The first 300 comments also
//! take a delivered receipt, as the board fixture's do; receipts are never
//! timed.
//!
//! Each window reports its mean and p99 as well as its median: merges and
//! checkpoints land on single writes, which a median hides.

use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph,
    WorkNodeKind,
};

/// Card-and-comment pairs each board takes.
const PAIRS: usize = 2_100;

/// The last pair of each timed window.
const WINDOW_ENDS: [usize; 3] = [300, 1_200, 2_100];

/// Pairs in each timed window.
const WINDOW: usize = 50;

/// Comments that take a delivered receipt, as the board fixture's first ones do.
const RECEIPTED: usize = 300;

/// The board fixture's body length, for cards and comments alike.
const BODY_CHARS: usize = 105_600;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn writer() -> Author {
    Author::new("writer").expect("author")
}

/// Mean, median, p99 and sum of one window's writes, in microseconds.
fn summary(spent: &[Duration]) -> String {
    let mut micros: Vec<u128> = spent.iter().map(Duration::as_micros).collect();
    micros.sort_unstable();
    let sum: u128 = micros.iter().sum();
    let rank = |fraction: f64| {
        // Nearest rank: the smallest value at or above that share of writes.
        let index = (fraction * micros.len() as f64).ceil() as usize;
        micros[index.clamp(1, micros.len()) - 1]
    };
    format!(
        "writes={} mean_us={} p50_us={} p99_us={} max_us={} sum_us={sum}",
        micros.len(),
        sum / micros.len() as u128,
        rank(0.50),
        rank(0.99),
        micros[micros.len() - 1],
    )
}

fn file_bytes(path: &Utf8PathBuf) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

async fn measure(column_count: usize) {
    let dir = tempfile::tempdir().expect("scratch dir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let wal = Utf8PathBuf::from(format!("{path}-wal"));
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph");
    let names: Vec<String> = (0..column_count).map(|i| format!("col-{i:02}")).collect();
    let columns = DeclaredColumns::new(names.iter().map(String::as_str)).expect("columns");
    let reader = Author::new("reader").expect("author");
    let body = "word ".repeat(BODY_CHARS / 5);

    let mut cards: Vec<Duration> = Vec::new();
    let mut comments: Vec<Duration> = Vec::new();
    for pair in 1..=PAIRS {
        let started = Instant::now();
        let card = work
            .create_card(
                NewCard {
                    key: format!("card-{pair:05}"),
                    author: writer(),
                    title: format!("card {pair}"),
                    column: names[pair % column_count].clone(),
                    body: format!("{pair} {body}"),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("the card");
        let card_spent = started.elapsed();

        let started = Instant::now();
        let comment = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("comment-{pair:05}"),
                    author: writer(),
                    body: format!("{pair} {body}"),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("the comment");
        let comment_spent = started.elapsed();

        if pair <= RECEIPTED {
            work.record_receipt(&comment.id, &reader, ReceiptStage::Delivered)
                .await
                .expect("the receipt");
        }

        let end = WINDOW_ENDS
            .iter()
            .find(|end| pair > **end - WINDOW && pair <= **end);
        if end.is_some() {
            cards.push(card_spent);
            comments.push(comment_spent);
        }
        if let Some(end) = end.filter(|end| pair == **end) {
            eprintln!(
                "write_cost_growth columns={column_count} window_end={end} kind=card {}",
                summary(&cards)
            );
            eprintln!(
                "write_cost_growth columns={column_count} window_end={end} kind=comment {}",
                summary(&comments)
            );
            eprintln!(
                "write_cost_growth columns={column_count} window_end={end} db_bytes={} wal_bytes={}",
                file_bytes(&path),
                file_bytes(&wal)
            );
            cards.clear();
            comments.clear();
        }
    }
}

#[tokio::test]
#[ignore = "MEASURE: prints write cost as one column's board grows; judges nothing; run by name"]
async fn measure_write_cost_growth_one_column() {
    measure(1).await;
}

#[tokio::test]
#[ignore = "MEASURE: prints write cost as a 64-column board grows; judges nothing; run by name"]
async fn measure_write_cost_growth_sixty_four_columns() {
    measure(64).await;
}
