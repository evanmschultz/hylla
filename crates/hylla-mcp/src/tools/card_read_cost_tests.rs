//! What the board tools themselves write, end to end, on a large board. The same counter
//! and the same board as `selection_writes` in `hylla-work`, which measures the storage
//! reads alone: this measures every read a tool takes, order rows, decisions and
//! settings among them, against the ruling that a read does not write.
//!
//! The counter covers the whole process, and this binary holds every test in the crate.
//! Nextest runs each test in a process of its own, which is what makes the count this
//! tool's. Under `cargo test` the test refuses, because the count would be every test's.

pub(in crate::tools) use super::big_board;

use std::sync::Arc;

use big_board::{COLUMN, SettledBoard, assert_counter_sees_writes, settled_board};
use hylla_config::{Cascade, Layer, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::write_counter::logical_bytes_written;

use super::*;
use crate::ScopeBinding;

const ORCH: &str = "orch";
const NAMED: &str = "selection-card";
/// What a move that lands may write: its own rows and their indexes.
const WRITE_LIMIT: u64 = 1024 * 1024;

async fn written_by<T>(run: impl std::future::Future<Output = T>) -> (T, u64) {
    let before = logical_bytes_written();
    let answer = run.await;
    (answer, logical_bytes_written() - before)
}

fn named_read() -> BoardGetParams {
    BoardGetParams {
        card_ids: Some(vec![NAMED.to_owned()]),
        ..BoardGetParams::default()
    }
}

fn card_get() -> CardGetParams {
    CardGetParams {
        card_id: NAMED.to_owned(),
        include_threads: None,
    }
}

fn children() -> CardChildrenParams {
    CardChildrenParams {
        card_key: NAMED.to_owned(),
        limit: None,
        cursor: None,
    }
}

fn move_to(key: &str, column: &str, position: u32) -> CardMoveParams {
    CardMoveParams {
        card_key: key.to_owned(),
        author: ORCH.to_owned(),
        column: column.to_owned(),
        position: Some(position),
    }
}

/// Each tool runs once before it is measured, so a connection opening is not counted as
/// a read's cost. A read that spilled would write on every run, so it is still seen.
#[tokio::test]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    ignore = "SKIP: no per-process write counter on this platform"
)]
async fn the_named_tools_write_nothing() {
    assert!(
        std::env::var_os("NEXTEST").is_some(),
        "the write counter covers the process, so this test needs nextest's one test per process"
    );
    let SettledBoard {
        dir, path, work, ..
    } = settled_board().await;
    let settings = hylla_settings::SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings");
    hylla_work::board_columns(&settings).await.expect("columns");
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let mut limits = Cascade::new();
    limits.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
    let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_settings(settings)
        .with_work_limits(hylla_work::WorkLimits::resolve(&limits).expect("limits"))
        .with_work(work);
    assert_counter_sees_writes(&dir);

    server.run_board_get(named_read()).await.expect("warm");
    server.run_card_get(card_get()).await.expect("warm");
    server.run_card_children(children()).await.expect("warm");
    server
        .run_card_move(move_to(NAMED, COLUMN, 0))
        .await
        .expect("warm");

    let (board, board_written) = written_by(server.run_board_get(named_read())).await;
    let (card, card_written) = written_by(server.run_card_get(card_get())).await;
    let (kids, kids_written) = written_by(server.run_card_children(children())).await;
    // A card put back in its own place stops before it writes, so what this writes is
    // what the plan's reads write.
    let (plan, plan_written) = written_by(server.run_card_move(move_to(NAMED, COLUMN, 0))).await;

    // A tool that read less would land on the limit for the wrong reason.
    let board = board.expect("the named read");
    assert_eq!(board.cards.len(), 1, "the card it names");
    let card = card.expect("the card read");
    assert!(
        !card.comments.is_empty(),
        "the card read must reach the card's comments"
    );
    assert_eq!(kids.expect("the children read").total, 0, "it has no child");
    assert!(
        !plan.expect("the move's plan").changed,
        "a card put back in its own place stops before it writes"
    );
    eprintln!(
        "named_tools board_get={board_written} card_get={card_written} \
         children={kids_written} move_plan={plan_written}"
    );
    assert_eq!(
        (board_written, card_written, kids_written, plan_written),
        (0, 0, 0, 0),
        "hylla_board_get, hylla_card_get, hylla_card_children and a move's plan"
    );

    // A move that lands in the board's large column, with an order row of every card
    // there: the one measured here that writes.
    hylla_test_support::sqlite_fault::truncate_wal(path.as_std_path());
    let wal_path = std::path::PathBuf::from(format!("{path}-wal"));
    let wal_before = std::fs::metadata(&wal_path)
        .expect("truncated fixture WAL")
        .len();
    assert_eq!(
        wal_before, 0,
        "the measurement starts after a complete WAL truncate"
    );
    use hylla_storage_sqlite::apply::placed_move_diagnostics;
    placed_move_diagnostics::begin(logical_bytes_written);
    let before = logical_bytes_written();
    let landed = server.run_card_move(move_to("move-newer", COLUMN, 0)).await;
    let after = logical_bytes_written();
    let landed_written = after - before;
    let samples = placed_move_diagnostics::finish();
    let wal_after = std::fs::metadata(&wal_path)
        .expect("measured fixture WAL")
        .len();
    let checkpoint = hylla_test_support::sqlite_fault::checkpoint_status(path.as_std_path());
    eprintln!(
        "placed_move wal_bytes_before={wal_before} wal_bytes_after={wal_after} post_interval_passive_checkpoint={checkpoint:?}"
    );
    let mut previous = before;
    for sample in samples {
        eprintln!(
            "placed_move stage={} bytes={} cumulative={} {}",
            sample.stage,
            sample.bytes - previous,
            sample.bytes - before,
            sample.detail,
        );
        previous = sample.bytes;
    }
    eprintln!("placed_move stage=tool.tail bytes={}", after - previous);
    assert!(landed.expect("the move").changed, "the move must land");
    eprintln!("placed_move logical_bytes_written={landed_written} limit={WRITE_LIMIT}");
    assert!(
        landed_written < WRITE_LIMIT,
        "one placed move wrote {landed_written} bytes, above the {WRITE_LIMIT} byte limit"
    );
}
