//! What `hylla_board_get` with no card named costs as the board grows. A page of
//! the board reads where every card sits, to count and filter them, and the
//! threads of the cards it returns: a board seven times larger costs the same
//! payload rows for a reply of the same size. The whole-graph read beside it is
//! the control, and the oracle the reply is held equal to. Card
//! speed-3-card-scoped-reads-2026-11-12.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{WorkGraph, WorkLimits};

use super::big_board::{FixtureSize, READER, copy_template_history, prepare_fixture_sized};
use super::*;
use crate::ScopeBinding;

/// A file-backed board of `cards` cards over four columns: each of the first hundred
/// cards by id carries two comments, one addressed to [`READER`] with its receipt,
/// and one question with its answer, whatever the board's size, so a page of them
/// reads the same rows on either size.
async fn sized_board(cards: usize) -> (tempfile::TempDir, HyllaServer) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph");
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
/// facts of the columns the page's cards sit in, grow with the board.
#[tokio::test]
async fn a_page_of_the_board_costs_its_own_cards_on_any_board_size() {
    let mut measured = Vec::new();
    for cards in [500, 3_500] {
        let (_dir, server) = sized_board(cards).await;
        let threads = measure(&server, || page(None)).await;
        let bare = measure(&server, || page(Some(false))).await;
        let column = measure(&server, || BoardGetParams {
            columns: Some(vec!["running".to_owned()]),
            ..page(None)
        })
        .await;
        println!("{cards} cards: threads {threads:?}; no threads {bare:?}; one column {column:?}");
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
