//! What `hylla_board_get` with no card named costs as the board grows. A page of
//! the board reads where every card sits, to count and filter them, and the
//! threads of the cards it returns: a board seven times larger costs the same
//! payload rows for a reply of the same size. The whole-graph read beside it is
//! the control, and the oracle the reply is held equal to. Card
//! speed-3-card-scoped-reads-2026-11-12.

use std::collections::BTreeSet;
use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{WorkGraph, WorkLimits};

use super::big_board::{
    COLUMN, FixtureSize, MOVE_COLUMN, READER, SPREAD_COLUMNS, copy_template_history,
    prepare_fixture_sized,
};
use super::*;
use crate::ScopeBinding;

/// A file-backed board of `cards` cards over four columns: each of the first hundred
/// cards by id carries two comments, one addressed to [`READER`] with its receipt,
/// and one question with its answer, whatever the board's size, so a page of them
/// reads the same rows on either size. The file is of `format`.
pub(super) async fn sized_board(
    cards: usize,
    format: BoardFormat,
) -> (tempfile::TempDir, HyllaServer) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph");
    assert_eq!(work.format(), format, "the board's format");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    let fixture = prepare_fixture_sized(
        &cascade,
        &limits,
        FixtureSize {
            cards,
            // On the first cards alone, so every page below holds the same ones.
            questions: 100,
            comments: 3 * cards,
            receipts: cards,
            addressed_to_reader: cards,
            receipts_for_reader: cards,
            pending_every: 10 * cards,
        },
    )
    .await;
    let scope = fixture.bulk.scope.clone();
    work.storage()
        .apply(fixture.bulk)
        .await
        .expect("bulk board");
    copy_template_history(&fixture.templates, &work, &scope).await;
    // The read every serve makes first, so no measured read pays for a backfill.
    work.recipient_ids_at(&[READER.to_owned()], work.high_water().await.expect("pin"))
        .await
        .expect("settling read");
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_work_limits(limits)
        .with_work(work);
    (dir, server)
}

/// A page of twenty cards that also counts each card's place.
fn page(include_threads: Option<bool>) -> BoardGetParams {
    BoardGetParams {
        limit: Some(20),
        include_threads,
        include_position: Some(true),
        ..BoardGetParams::default()
    }
}

/// Payload rows and VM steps the store ran for one read.
pub(super) async fn cost<T>(
    server: &HyllaServer,
    read: impl std::future::Future<Output = T>,
) -> (T, u64, u64) {
    let work = server.work_graph().expect("work graph");
    let rows = work.reader_payload_row_count().expect("real adapter");
    let steps = work.reader_vm_step_count().expect("real adapter");
    let out = read.await;
    (
        out,
        work.reader_payload_row_count().expect("real adapter") - rows,
        work.reader_vm_step_count().expect("real adapter") - steps,
    )
}

#[derive(Debug, Clone)]
struct Measured {
    rows: u64,
    steps: u64,
    whole_rows: u64,
    whole_steps: u64,
    /// The columns the reply's cards sit in.
    columns: BTreeSet<String>,
}

async fn measure(server: &HyllaServer, params: impl Fn() -> BoardGetParams) -> Measured {
    // Each read runs once first, so a connection opening is not counted.
    server.run_board_get(params()).await.expect("warm");
    let (scoped, rows, steps) = cost(server, server.run_board_get(params())).await;
    let (whole, whole_rows, whole_steps) = cost(server, server.run_board_get_whole(params())).await;
    let scoped = scoped.expect("scoped read");
    let columns = scoped
        .cards
        .iter()
        .filter_map(|card| card.column.clone())
        .collect();
    let scoped = serde_json::to_string(&scoped).expect("json");
    let whole = serde_json::to_string(&whole.expect("whole read")).expect("json");
    assert_eq!(scoped, whole, "the page reads as the whole graph read says");
    Measured {
        rows,
        steps,
        whole_rows,
        whole_steps,
        columns,
    }
}

/// The smaller of the two boards a page is read on.
pub(super) const SMALL: usize = 500;
/// The larger of the two boards a page is read on.
pub(super) const LARGE: usize = 3_500;

/// The most VM steps a page may add, from `SMALL` cards to `LARGE`, for each
/// card added to the columns its cards sit in.
#[derive(Debug, Clone, Copy)]
struct StepCeiling {
    /// A page of the whole board, with threads or without.
    page: u64,
    /// A page of the `running` column.
    one_column: u64,
}

/// About a tenth above what legacy measures a card: 350 steps for a page of
/// the whole board, 497 for a page of one column.
const LEGACY_CEILING: StepCeiling = StepCeiling {
    page: 385,
    one_column: 547,
};

/// About a tenth above what compact measures a card: 276 steps for a page of
/// the whole board, 312 for a page of one column.
const COMPACT_CEILING: StepCeiling = StepCeiling {
    page: 304,
    one_column: 344,
};

/// How many cards of a `sized_board` of `cards` sit in `column`, as the shared
/// fixture lays them out: its first three in `COLUMN`, `MOVE_COLUMN` and
/// `MOVE_COLUMN`, and the card of each later index in
/// `SPREAD_COLUMNS[index % SPREAD_COLUMNS.len()]`.
fn cards_in(column: &str, cards: usize) -> u64 {
    let written = [COLUMN, MOVE_COLUMN, MOVE_COLUMN];
    let first = written.iter().filter(|name| **name == column).count();
    let spread = (written.len()..cards)
        .filter(|index| SPREAD_COLUMNS[index % SPREAD_COLUMNS.len()] == column)
        .count();
    u64::try_from(first + spread).expect("small")
}

/// The cards added to `columns` from `SMALL` cards to `LARGE`.
fn added_cards(columns: &BTreeSet<String>) -> u64 {
    columns
        .iter()
        .map(|column| cards_in(column, LARGE) - cards_in(column, SMALL))
        .sum()
}

/// The three pages read on one board.
#[derive(Debug, Clone)]
struct PageReads {
    threads: Measured,
    bare: Measured,
    column: Measured,
}

async fn page_reads(cards: usize, format: BoardFormat) -> PageReads {
    let (_dir, server) = sized_board(cards, format).await;
    let threads = measure(&server, || page(Some(true))).await;
    let bare = measure(&server, || page(None)).await;
    let column = measure(&server, || BoardGetParams {
        columns: Some(vec!["running".to_owned()]),
        ..page(Some(true))
    })
    .await;
    println!(
        "{format} {cards} cards: threads {threads:?}; no threads {bare:?}; one column {column:?}"
    );
    PageReads {
        threads,
        bare,
        column,
    }
}

/// One case: its name, its page on the small and the large board, and the most
/// steps it may add a card.
type Case<'a> = (&'static str, &'a Measured, &'a Measured, u64);

fn cases<'a>(format: BoardFormat, small: &'a PageReads, large: &'a PageReads) -> [Case<'a>; 3] {
    let ceiling = match format {
        BoardFormat::Legacy => LEGACY_CEILING,
        BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
        BoardFormat::Compact => COMPACT_CEILING,
    };
    [
        ("threads", &small.threads, &large.threads, ceiling.page),
        ("no threads", &small.bare, &large.bare, ceiling.page),
        (
            "one column",
            &small.column,
            &large.column,
            ceiling.one_column,
        ),
    ]
}

fn assert_page_cost(what: &str, small: &Measured, large: &Measured, ceiling: u64) {
    // Control: the whole-graph read grows with the board.
    assert!(
        large.whole_rows > 5 * small.whole_rows,
        "{what}: control {} -> {}",
        small.whole_rows,
        large.whole_rows
    );
    assert_eq!(
        small.rows, large.rows,
        "{what}: a page reads {} payload rows on {SMALL} cards and {} on {LARGE}",
        small.rows, large.rows
    );
    for (cards, read) in [(SMALL, small), (LARGE, large)] {
        assert!(
            read.steps < read.whole_steps,
            "{what}: on {cards} cards the page ran {} VM steps; the whole-graph read {}",
            read.steps,
            read.whole_steps
        );
    }
    assert_eq!(
        small.columns, large.columns,
        "{what}: the page's cards sit in the same columns on both boards"
    );
    let added = added_cards(&large.columns);
    // Control: the page's columns gain cards, so the ceiling bounds something.
    assert!(added > 0, "{what}: no cards added to {:?}", large.columns);
    let grew = large.steps.saturating_sub(small.steps);
    assert!(
        grew <= ceiling * added,
        "{what}: VM steps grew by {grew} for {added} cards added to {:?}, more than \
         {ceiling} a card",
        large.columns
    );
}

/// A page of twenty cards that counts places (`include_position: true`) reads the same
/// payload rows on 500 cards and on 3,500, with threads, without, and of one column, and
/// runs fewer VM steps than the whole-graph read on both. Its steps grow with the cards in
/// the columns the page's cards sit in, because the order read counts each card's place in
/// its column, by no more than the format's `StepCeiling` for each card added there.
/// The default page, which counts no place, is `card_position_tests`'s.
/// Cards in other columns cost the page nothing: the storage test
/// `a_card_orders_read_costs_its_own_column_and_threads_alone` holds that. On both
/// board-file formats.
#[tokio::test]
async fn a_page_of_the_board_costs_its_own_cards_on_any_board_size() {
    let mut boards = Vec::new();
    for format in BOARD_FORMATS {
        let small = page_reads(SMALL, format).await;
        let large = page_reads(LARGE, format).await;
        boards.push((format, small, large));
    }
    // Every format's growth prints before any bound is held.
    for (format, small, large) in &boards {
        for (what, small, large, ceiling) in cases(*format, small, large) {
            let grew = large.steps.saturating_sub(small.steps);
            let added = added_cards(&large.columns);
            println!(
                "{format}, {what}: VM steps grew by {grew} for {added} cards added to {:?}, \
                 {} a card; ceiling {ceiling}",
                large.columns,
                grew / added.max(1)
            );
        }
    }
    for (format, small, large) in &boards {
        assert_eq!(
            large.column.columns,
            BTreeSet::from(["running".to_owned()]),
            "{format}: a page of one column holds that column's cards alone"
        );
        for (what, small, large, ceiling) in cases(*format, small, large) {
            assert_page_cost(&format!("{format}, {what}"), small, large, ceiling);
        }
    }
}

/// What `hylla_board_get` with no limit costs, with threads and without, beside
/// the whole-graph read: wall time, payload rows and VM steps, one
/// `BOARD_GET_UNLIMITED` line for each read. It asserts only that the two replies
/// are equal. Card speed-3-card-scoped-reads-2026-11-12.
#[tokio::test]
#[ignore = "a measurement run by hand: what an unlimited board read costs on 500 and 3,500 cards; card speed-3-card-scoped-reads-2026-11-12"]
async fn an_unlimited_board_read_is_measured() {
    for format in BOARD_FORMATS {
        for cards in [500, 3_500] {
            let (_dir, server) = sized_board(cards, format).await;
            for (what, include_threads) in [("threads", Some(true)), ("no threads", None)] {
                let params = || BoardGetParams {
                    include_threads,
                    ..BoardGetParams::default()
                };
                // Each read runs once first, so a connection opening is not counted.
                server.run_board_get_scoped(params()).await.expect("warm");
                server.run_board_get_whole(params()).await.expect("warm");
                let started = std::time::Instant::now();
                let (scoped, rows, steps) =
                    cost(&server, server.run_board_get_scoped(params())).await;
                let ms = started.elapsed().as_secs_f64() * 1e3;
                let started = std::time::Instant::now();
                let (whole, whole_rows, whole_steps) =
                    cost(&server, server.run_board_get_whole(params())).await;
                let whole_ms = started.elapsed().as_secs_f64() * 1e3;
                println!(
                    "BOARD_GET_UNLIMITED {format} {cards} cards, {what}, card-scoped: \
                     {ms:.1} ms, {rows} payload rows, {steps} VM steps"
                );
                println!(
                    "BOARD_GET_UNLIMITED {format} {cards} cards, {what}, whole graph: \
                     {whole_ms:.1} ms, {whole_rows} payload rows, {whole_steps} VM steps"
                );
                assert_eq!(
                    serde_json::to_string(&scoped.expect("scoped read")).expect("json"),
                    serde_json::to_string(&whole.expect("whole read")).expect("json"),
                    "{format} {cards} cards, {what}"
                );
            }
        }
    }
}

/// One served read beside the whole-graph read: both replies as JSON, and what
/// each cost in (payload rows, VM steps).
async fn served_and_whole(
    server: &HyllaServer,
    params: impl Fn() -> BoardGetParams,
) -> ((u64, u64), (u64, u64)) {
    server.run_board_get(params()).await.expect("warm");
    server.run_board_get_whole(params()).await.expect("warm");
    let (served, rows, steps) = cost(server, server.run_board_get(params())).await;
    let (whole, whole_rows, whole_steps) = cost(server, server.run_board_get_whole(params())).await;
    assert_eq!(
        serde_json::to_string(&served.expect("served read")).expect("json"),
        serde_json::to_string(&whole.expect("whole read")).expect("json"),
    );
    ((rows, steps), (whole_rows, whole_steps))
}

/// One wide read: what it is, its limit, `include_threads` and `changed_since`.
type WideRead = (&'static str, Option<u32>, Option<bool>, Option<i64>);

/// A read whose reply holds much of the board never costs more than the
/// whole-graph read: with no limit, with `changed_since`, and with a limit of
/// more than a quarter of the cards shown. On both board-file formats.
#[tokio::test]
async fn a_read_of_much_of_the_board_costs_no_more_than_the_whole_graph_read() {
    for format in BOARD_FORMATS {
        let (_dir, server) = sized_board(3_500, format).await;
        let latest = server
            .run_board_get(BoardGetParams::default())
            .await
            .expect("board")
            .cards
            .iter()
            .map(|card| card.updated_seq)
            .max()
            .expect("cards");
        // (what, limit, include_threads, changed_since)
        let reads: [WideRead; 4] = [
            ("no limit", None, Some(true), None),
            ("no limit, no threads", None, None, None),
            ("changed since 0", None, Some(true), Some(0)),
            (
                "changed since the latest write, a page",
                Some(20),
                Some(true),
                Some(latest),
            ),
        ];
        for (what, limit, include_threads, changed_since) in reads {
            let ((rows, steps), (whole_rows, whole_steps)) =
                served_and_whole(&server, || BoardGetParams {
                    limit,
                    include_threads,
                    changed_since,
                    ..BoardGetParams::default()
                })
                .await;
            assert!(
                rows <= whole_rows && steps <= whole_steps,
                "{format}, {what}: served {rows} rows and {steps} steps; the whole-graph \
                 read {whole_rows} and {whole_steps}"
            );
        }
    }
}

/// The served read takes the card-scoped read up to a quarter of the cards
/// shown and the whole-graph read from one card more. The cards shown are
/// one column's, so the rule is seen to count what the request shows, not
/// every card of the board.
#[tokio::test]
async fn a_page_of_a_quarter_of_the_board_is_the_last_the_scoped_read_serves() {
    let (_dir, server) = sized_board(500, BoardFormat::Legacy).await;
    let one_column = || Some(vec!["running".to_owned()]);
    let shown = server
        .run_board_get(BoardGetParams {
            columns: one_column(),
            ..BoardGetParams::default()
        })
        .await
        .expect("board")
        .cards
        .len();
    assert!(
        (8..400).contains(&shown),
        "control: one column of the 500 cards, {shown}"
    );
    let quarter = u32::try_from(shown / 4).expect("small");
    let limited = |limit: u32| {
        move || BoardGetParams {
            limit: Some(limit),
            columns: one_column(),
            ..BoardGetParams::default()
        }
    };
    let ((rows, _), (whole_rows, _)) = served_and_whole(&server, limited(quarter)).await;
    assert!(
        rows < whole_rows,
        "a quarter is scoped: {rows} of {whole_rows}"
    );
    // The served read has also read where every card sits, which maps no
    // payload row; so the rows are equal and the steps are not compared.
    let ((rows, _), (whole_rows, _)) = served_and_whole(&server, limited(quarter + 1)).await;
    assert_eq!(rows, whole_rows, "one card more reads the whole graph");
}
