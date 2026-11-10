//! Board reads must not write the disk. SQLite builds a temporary B-tree for a bound
//! `IN` list or a materialized table and spills it to a temp file once it outgrows
//! the temp cache, so a read that builds a large one writes the file every time it
//! runs. Real SQLite file, real reads, real process counter.
//!
//! A read's limit is 0 bytes, because the ruling is that a read does not write. Only a
//! move that lands, which does write, has a limit above that.
//!
//! The counter covers the whole process, so this file keeps to its own test binary
//! and the mutex keeps its tests to one at a time within one process: no other test
//! in that process writes during a measurement.

#[path = "support/big_board.rs"]
mod big_board;

use big_board::{
    CARDS, COLUMN, COMMENTS, MOVE_COLUMN, NAMED_CARD_EVERY, RECEIPTS, RECEIPTS_FOR_READER,
    SPREAD_COLUMNS, SettledBoard, assert_counter_sees_writes, settled_board,
};
use camino::Utf8Path;
use hylla_model::Snapshot;
use hylla_settings::SettingsDb;
use hylla_work::write_counter::logical_bytes_written;
use hylla_work::{Author, Board};

static ONE_MEASURE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What a move that lands may write: its own rows and their indexes.
const WRITE_LIMIT: u64 = 1024 * 1024;

/// Materializing the edges in scope at the pin is what no facts read may do. A plain
/// connection carries none of the adapter's tuning, so it shows what that table does
/// at SQLite's defaults, over the rows a facts read at this pin would see. It must
/// spill past the limit: else this fixture could not catch a facts read that spills,
/// and a low count would prove nothing.
fn assert_default_connection_spills(path: &Utf8Path, pin: Snapshot) -> u64 {
    let plain = rusqlite::Connection::open(path).expect("plain connection");
    plain
        .pragma_update(None, "query_only", true)
        .expect("query only");
    let before = logical_bytes_written();
    let (edges, bytes): (i64, i64) = plain
        .query_row(
            "WITH e AS MATERIALIZED (SELECT from_id, to_id, relation_kind FROM edges
                 WHERE scope_kind = 'artifact' AND artifact_id = 'hylla.work' AND branch = 'main'
                 AND version_start <= ?1 AND (version_end IS NULL OR version_end > ?1)
                 UNION ALL SELECT id, item, 'receipt_of' FROM work_current_receipts
                 WHERE scope_kind = 'artifact' AND artifact_id = 'hylla.work' AND branch = 'main')
             SELECT count(*), sum(length(from_id) + length(to_id) + length(relation_kind)) FROM e",
            [pin.value()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("materialize the edges");
    let spilled = logical_bytes_written() - before;
    eprintln!("spill control edges={edges} column_bytes={bytes} logical_bytes_written={spilled}");
    assert!(
        edges >= (COMMENTS + RECEIPTS) as i64,
        "the spill control read {edges} edges at the pin, so it measures other rows than the \
         facts read does"
    );
    assert!(
        spilled >= WRITE_LIMIT,
        "materializing {edges} edges of {bytes} column bytes wrote {spilled} bytes on a plain \
         connection, under the {WRITE_LIMIT} byte limit, so this fixture cannot see a spill"
    );
    spilled
}

#[tokio::test]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    ignore = "SKIP: no per-process write counter on this platform"
)]
async fn recipient_selection_after_an_unaddressed_comment_writes_nothing() {
    let _measuring = ONE_MEASURE_AT_A_TIME.lock().await;
    let SettledBoard {
        dir,
        path,
        work,
        seeded,
        names,
        pin,
        ..
    } = settled_board().await;
    let plain = rusqlite::Connection::open(&path).expect("owned metadata fixture");
    let mut statement = plain
        .prepare(
            "SELECT count(*) FROM work_current_receipts WHERE scope_kind='artifact'
         AND artifact_id='hylla.work' AND branch='main' AND recipient=?1",
        )
        .expect("literal recipient count");
    let mut metadata_rows = 0_i64;
    for name in &names {
        metadata_rows += statement
            .query_row([name], |row| row.get::<_, i64>(0))
            .expect("current receipt fixture rows");
    }
    let template = work
        .id_for(hylla_work::WorkNodeKind::Comment, "selection-template")
        .expect("template comment id");
    let template_stages: Vec<String> = plain
        .prepare(
            "SELECT stage FROM work_current_receipts WHERE scope_kind='artifact'
             AND artifact_id='hylla.work' AND branch='main' AND item=?1 AND recipient=?2
             ORDER BY stage",
        )
        .expect("template receipt query")
        .query_map(
            rusqlite::params![template.as_str(), big_board::READER],
            |row| row.get(0),
        )
        .expect("template receipts")
        .collect::<Result<_, _>>()
        .expect("template receipt stages");
    assert_eq!(
        template_stages,
        ["delivered", "received"],
        "both real template receipts retained"
    );
    assert_eq!(
        metadata_rows,
        (RECEIPTS_FOR_READER + template_stages.len()) as i64,
        "full receipt fixture and its two template receipts retained in current metadata"
    );
    assert_counter_sees_writes(&dir);

    let before = logical_bytes_written();
    let result = work.recipient_ids_timed_at(&names, pin).await;
    let written = logical_bytes_written() - before;

    let (mut ids, _, _, _, _, receipt_counts) = result.expect("measured selection");
    assert_eq!(
        receipt_counts,
        [0, 0],
        "current metadata selection must not hydrate legacy receipt graph rows"
    );
    ids.sort();
    assert_eq!(ids, seeded.expected, "measured selection");
    eprintln!("selection logical_bytes_written={written}");
    assert_eq!(written, 0, "one recipient selection wrote the disk");
}

/// `Board::place_outcome` is what `hylla_card_move` calls. A card put back in its own
/// place stops at the early return before any write, so all the path writes here is
/// what its plan's reads write: that move proves nothing about a move that lands,
/// which `a_real_move_within_a_column_writes_under_one_mib` measures. The facts read
/// is the column's, the largest a move takes.
#[tokio::test]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    ignore = "SKIP: no per-process write counter on this platform"
)]
async fn the_facts_read_and_a_moves_plan_write_nothing() {
    let _measuring = ONE_MEASURE_AT_A_TIME.lock().await;
    let SettledBoard {
        dir,
        path,
        work,
        seeded,
        pin,
        ..
    } = settled_board().await;
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    let card = work.node(&seeded.card).await.expect("card");
    let by = Author::new("writer").expect("author");
    let board = Board::new(&work, &settings);
    assert_counter_sees_writes(&dir);
    let spilled = assert_default_connection_spills(&path, pin);

    let before = logical_bytes_written();
    let facts = work
        .card_facts_in_columns_at(&[COLUMN.to_owned()], pin)
        .await;
    let facts_written = logical_bytes_written() - before;

    let before = logical_bytes_written();
    let moved = board.place_outcome(&card, &by, COLUMN, Some(0)).await;
    let plan_written = logical_bytes_written() - before;

    // A read that stopped reaching the cards or the thread rows, or a move that
    // wrote, would land on the limit below for the wrong reason.
    let facts = facts.expect("measured facts read");
    assert_eq!(
        facts.len(),
        CARDS.div_ceil(SPREAD_COLUMNS.len()),
        "the column's cards, each once"
    );
    let on_top = facts
        .iter()
        .find(|fact| fact.id == seeded.card)
        .expect("the named card among them");
    assert_eq!(
        on_top.column.as_deref(),
        Some(COLUMN),
        "measured facts read"
    );
    assert!(
        on_top.thread_latest > on_top.current_start,
        "the facts read must see the comment written after the card"
    );
    assert!(
        !moved.expect("measured move").changed,
        "a card put back in its own place stops before it writes"
    );
    eprintln!(
        "facts logical_bytes_written={facts_written} \
         move_plan logical_bytes_written={plan_written} \
         plain_connection_spill={spilled}"
    );
    assert_eq!(
        (facts_written, plan_written),
        (0, 0),
        "the facts read and a move's plan, against {spilled} bytes on a plain connection"
    );
}

/// A move that lands: its reads of two cards, and its own write. That write goes to
/// the file, so this limit is what a real move may cost, not a claim it writes nothing.
#[tokio::test]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    ignore = "SKIP: no per-process write counter on this platform"
)]
async fn a_real_move_within_a_column_writes_under_one_mib() {
    let _measuring = ONE_MEASURE_AT_A_TIME.lock().await;
    let SettledBoard {
        dir,
        path,
        work,
        seeded,
        ..
    } = settled_board().await;
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    let newer = work.node(&seeded.newer).await.expect("card");
    let by = Author::new("writer").expect("author");
    let board = Board::new(&work, &settings);
    assert_counter_sees_writes(&dir);
    // A checkpoint the fixture's bulk write left owed would land on the next write
    // and count against it.
    let checkpoint = rusqlite::Connection::open(&path).expect("plain connection");
    let blocked: i64 = checkpoint
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", (), |row| row.get(0))
        .expect("checkpoint");
    assert_eq!(blocked, 0, "the checkpoint must complete");
    drop(checkpoint);

    let before = logical_bytes_written();
    let moved = board.place_outcome(&newer, &by, MOVE_COLUMN, Some(1)).await;
    let written = logical_bytes_written() - before;

    assert!(moved.expect("measured move").changed, "the move must land");
    let at = work.high_water().await.expect("pin");
    let order = work
        .column_orders_head_at(&[MOVE_COLUMN.to_owned()], at)
        .await
        .expect("order rows")
        .order_node(MOVE_COLUMN)
        .expect("order row")
        .and_then(|row| row.order)
        .expect("the move wrote an order");
    assert_eq!(
        order,
        [seeded.older, seeded.newer],
        "its place in the column"
    );
    eprintln!("real_move logical_bytes_written={written} limit={WRITE_LIMIT}");
    assert!(
        written < WRITE_LIMIT,
        "one real move wrote {written} bytes, above the {WRITE_LIMIT} byte limit"
    );
}

/// What the storage reads of a named `hylla_board_get` and `hylla_card_get` write, on
/// the busiest card: its own facts, its column's, and its thread. The tools' other reads
/// and the tools themselves are measured by `the_named_tools_write_nothing` in
/// `hylla-mcp`.
#[tokio::test]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    ignore = "SKIP: no per-process write counter on this platform"
)]
async fn a_named_cards_reads_write_nothing() {
    let _measuring = ONE_MEASURE_AT_A_TIME.lock().await;
    let SettledBoard {
        dir,
        work,
        seeded,
        pin,
        ..
    } = settled_board().await;
    assert_counter_sees_writes(&dir);

    let before = logical_bytes_written();
    let own = work
        .card_facts_of_at(std::slice::from_ref(&seeded.card), pin)
        .await;
    let own_written = logical_bytes_written() - before;

    let before = logical_bytes_written();
    let column = work
        .card_facts_in_columns_at(&[COLUMN.to_owned()], pin)
        .await;
    let column_written = logical_bytes_written() - before;

    let before = logical_bytes_written();
    let thread = work.card_thread_head_at(&seeded.card, pin).await;
    let thread_written = logical_bytes_written() - before;

    let own = own.expect("its own facts");
    assert_eq!(own.len(), 1, "the named card");
    assert!(own[0].thread_latest > own[0].current_start, "its activity");
    let column = column.expect("its column's facts");
    assert_eq!(
        column.len(),
        CARDS.div_ceil(SPREAD_COLUMNS.len()),
        "its column's cards, and no others"
    );
    // The column's read pays for each card's thread only if the other cards have one.
    let beside = column
        .iter()
        .find(|fact| fact.id != seeded.card)
        .expect("a card beside the named one");
    let beside = work
        .card_thread_head_at(&beside.id, pin)
        .await
        .expect("the thread of a card beside it");
    assert!(
        beside.rows_read() > 1,
        "the comments must spread over the column's cards"
    );
    assert!(
        thread.expect("its thread").rows_read() >= COMMENTS / NAMED_CARD_EVERY,
        "the thread read must reach the card's comments"
    );
    eprintln!("named_card own={own_written} column={column_written} thread={thread_written}");
    assert_eq!(
        (own_written, column_written, thread_written),
        (0, 0, 0),
        "its facts, its column and its thread"
    );
}
