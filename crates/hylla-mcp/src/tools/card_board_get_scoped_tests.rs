//! What `hylla_board_get` with no card named costs as the board grows. A page of
//! the board reads where every card sits, to count and filter them, and the
//! threads of the cards it returns: a board seven times larger costs the same
//! payload rows for a reply of the same size. The whole-graph read beside it is
//! the control, and the oracle the reply is held equal to. Card
//! speed-3-card-scoped-reads-2026-11-12.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{WorkGraph, WorkLimits};

use super::big_board::{FixtureSize, READER, copy_template_history, prepare_fixture_sized};
use super::*;
use crate::ScopeBinding;

/// A file-backed board of `cards` cards over four columns: each of the first hundred
/// cards by id carries two comments, one addressed to [`READER`] with its receipt,
/// and one question with its answer, whatever the board's size, so a page of them
/// reads the same rows on either size. The file is of `format`.
async fn sized_board(cards: usize, format: BoardFormat) -> (tempfile::TempDir, HyllaServer) {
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

fn page(include_threads: Option<bool>) -> BoardGetParams {
    BoardGetParams {
        limit: Some(20),
        include_threads,
        ..BoardGetParams::default()
    }
}

/// Payload rows and VM steps the store ran for one read.
async fn cost<T>(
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

#[derive(Debug, Clone, Copy)]
struct Measured {
    rows: u64,
    steps: u64,
    whole_rows: u64,
    whole_steps: u64,
}

async fn measure(server: &HyllaServer, params: impl Fn() -> BoardGetParams) -> Measured {
    // Each read runs once first, so a connection opening is not counted.
    server.run_board_get(params()).await.expect("warm");
    let (scoped, rows, steps) = cost(server, server.run_board_get(params())).await;
    let (whole, whole_rows, whole_steps) = cost(server, server.run_board_get_whole(params())).await;
    let scoped = serde_json::to_string(&scoped.expect("scoped read")).expect("json");
    let whole = serde_json::to_string(&whole.expect("whole read")).expect("json");
    assert_eq!(scoped, whole, "the page reads as the whole graph read says");
    Measured {
        rows,
        steps,
        whole_rows,
        whole_steps,
    }
}

/// A page of twenty cards costs the same payload rows on 500 cards and on 3,500,
/// with threads and without, and its VM steps grow by no more than a small part of
/// what the whole-graph read's grow by: only where every card sits, and the order
/// facts of the columns the page's cards sit in, grow with the board. On both
/// board-file formats.
#[tokio::test]
async fn a_page_of_the_board_costs_its_own_cards_on_any_board_size() {
    for format in BOARD_FORMATS {
        a_page_costs_its_own_cards_as(format).await;
    }
}

async fn a_page_costs_its_own_cards_as(format: BoardFormat) {
    let mut measured = Vec::new();
    for cards in [500, 3_500] {
        let (_dir, server) = sized_board(cards, format).await;
        let threads = measure(&server, || page(None)).await;
        let bare = measure(&server, || page(Some(false))).await;
        let column = measure(&server, || BoardGetParams {
            columns: Some(vec!["running".to_owned()]),
            ..page(None)
        })
        .await;
        println!(
            "{format} {cards} cards: threads {threads:?}; no threads {bare:?}; one column {column:?}"
        );
        measured.push((cards, threads, bare, column));
    }
    let [
        (_, small, small_bare, small_column),
        (_, large, large_bare, large_column),
    ] = measured[..]
    else {
        unreachable!("two boards")
    };
    for (what, small, large) in [
        ("threads", small, large),
        ("no threads", small_bare, large_bare),
        ("one column", small_column, large_column),
    ] {
        let what = format!("{format}, {what}");
        // Control: the whole-graph read grows with the board.
        assert!(
            large.whole_rows > 5 * small.whole_rows,
            "{what}: control {} -> {}",
            small.whole_rows,
            large.whole_rows
        );
        assert_eq!(
            small.rows, large.rows,
            "{what}: a page reads {} payload rows on 500 cards and {} on 3,500",
            small.rows, large.rows
        );
        let grew = large.steps.saturating_sub(small.steps);
        let whole_grew = large.whole_steps.saturating_sub(small.whole_steps);
        assert!(
            grew * 5 < whole_grew,
            "{what}: VM steps grew by {grew} from 500 to 3,500 cards; the whole-graph \
             read's grew by {whole_grew}"
        );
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
            for (what, include_threads) in [("threads", None), ("no threads", Some(false))] {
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
            ("no limit", None, None, None),
            ("no limit, no threads", None, Some(false), None),
            ("changed since 0", None, None, Some(0)),
            (
                "changed since the latest write, a page",
                Some(20),
                None,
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
