//! What the delivery policy's column choices cost. Settings opens that section
//! on the desktop and the phone, and it needs only the column names, so the
//! answer must come from settings.db alone and never read the board.
//!
//! The real adapter counts payload rows and mapped edge rows; settings reads
//! and latency are not measured here.

#![cfg(feature = "work-board")]

#[path = "../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use hylla_fe_api::KanbanColumn;
use hylla_fe_api::board_delivery::board_columns;
use hylla_fe_api::work_board::kanban_board;
use hylla_settings::SettingsDb;
use hylla_work::WorkGraph;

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

/// The columns on a large board read no work row and map no edge, where the
/// whole-board read they replace reads the board; and they are the board's own
/// columns, less the card order.
#[tokio::test]
async fn the_board_columns_read_no_work_row() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;

    let (row0, edge0) = (rows(work), edges(work));
    let columns = board_columns(&settings).await.expect("columns");
    let (column_rows, column_edges) = (rows(work) - row0, edges(work) - edge0);

    let (row0, edge0) = (rows(work), edges(work));
    let board = kanban_board(work, &settings, None).await.expect("board");
    let (board_rows, board_edges) = (rows(work) - row0, edges(work) - edge0);

    eprintln!(
        "board columns: rows={column_rows} edges={column_edges}; \
         whole board: rows={board_rows} edges={board_edges}"
    );
    assert!(
        board_rows > big_board::COMMENTS as u64,
        "the observer must see the whole-board read the columns replace"
    );
    assert_eq!(column_rows, 0, "the columns read {column_rows} work rows");
    assert_eq!(column_edges, 0, "the columns mapped {column_edges} edges");
    let unordered: Vec<KanbanColumn> = board
        .columns
        .into_iter()
        .map(|c| KanbanColumn {
            order: Vec::new(),
            ..c
        })
        .collect();
    assert!(!columns.is_empty());
    assert_eq!(columns, unordered);
}
