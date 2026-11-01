//! "A whole listing is pages": orch's restatement of DL-710's proof, on card 67d51015.
//! Every card once, at one pin, however the board changes between pages, and each page
//! under the size a client shows whole.
//!
//! A page's cost grows with the cards on the board and not with their threads: it reads
//! one place row per card to find its positions, then the threads of its own cards.
//! `reader_payload_row_count` counts stored rows mapped with their content, and sees
//! neither the place list nor the facts read. So each test guards one thing:
//! - `a_whole_listing_is_pages`: each position once, at the pin, under the text bound,
//!   mapping only the page's rows and the rows closed since the pin.
//! - `a_page_maps_only_its_own_rows_on_a_smaller_board`: mapped rows, at another size.
//! - `the_place_lists_cost_does_not_grow_with_comments`, in `hylla-storage-sqlite`: the
//!   place list's VM steps, comments added and cards held fixed.
//! - `a_page_reads_past_a_bad_thread_on_a_card_it_does_not_hold`, in
//!   `card_bulk_read_tests.rs`: a listing takes the place list, not the facts read.
//!
//! The time printed per page holds the place list's cost, so it grows with the cards
//! while the mapped rows stay flat.

#[path = "../../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use big_board::{BoardSize, COMMENTS, RECEIPTS, SettledBoard, settled_board_of};
use camino::Utf8Path;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph, WorkNodeKind};

use super::*;
use crate::ScopeBinding;

const BOARD_CARDS: usize = 4_200;
const SMALLER_BOARD_CARDS: usize = 2_100;
const PAGE: u32 = 200;
const PAGE_ROWS: u64 = PAGE as u64;
/// A tripwire, so a row that grows shows here: a full page measures about 38,000 characters.
/// No ruling holds this figure, and it says nothing of what a client takes.
const TEXT_BOUND: usize = 45_000;
/// The title length the real-stdio listing test uses.
const TITLE_CHARS: usize = 90;
/// A column the fixture's server declares, private to the person by default.
const PRIVATE: &str = "drafts";

fn page_at(listing: &str, offset: usize) -> BoardSearchParams {
    BoardSearchParams {
        listing: Some(listing.to_owned()),
        offset: Some(offset),
        limit: Some(PAGE),
        ..BoardSearchParams::default()
    }
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "done", PRIVATE]).expect("columns")
}

fn by() -> Author {
    Author::new("writer").expect("author")
}

async fn server_over(path: &Utf8Path, work: WorkGraph) -> HyllaServer {
    let settings = hylla_settings::SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings");
    hylla_work::board_columns(&settings).await.expect("columns");
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let mut limits = Cascade::new();
    limits.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
    HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_settings(settings)
        .with_work_limits(hylla_work::WorkLimits::resolve(&limits).expect("limits"))
        .with_work(work)
}

async fn writer_at(path: &Utf8Path) -> WorkGraph {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    WorkGraph::open_at(path, &cascade).await.expect("writer")
}

fn row_keys(output: &BoardSearchOutput) -> Vec<String> {
    output
        .cards
        .iter()
        .map(|card| card.card_id.clone().expect("the default row names the key"))
        .collect()
}

fn text_of(output: &BoardSearchOutput) -> usize {
    serde_json::to_string(output).expect("wire").len()
}

/// Four thousand cards, read by disjoint ranges with a write landing during every
/// page: moves, new cards, and one card going private. Each position comes back once,
/// as a row or as withheld, and no row is from after the pin.
#[tokio::test]
async fn a_whole_listing_is_pages() {
    let SettledBoard {
        dir: _dir,
        path,
        work,
        ..
    } = settled_board_of(BoardSize {
        cards: BOARD_CARDS,
        title_chars: Some(TITLE_CHARS),
    })
    .await;
    let writer = writer_at(&path).await;
    let server = server_over(&path, work).await;
    let reader = server.work_graph().expect("work graph");

    // The whole-board read, for what a page would cost if it read as this does.
    let before = reader.reader_payload_row_count().expect("counter");
    let whole = server
        .run_board_search(BoardSearchParams::default())
        .await
        .expect("the whole listing");
    let whole_rows = reader.reader_payload_row_count().expect("counter") - before;
    assert_eq!(whole.cards.len(), BOARD_CARDS, "every card");
    assert!(
        whole_rows >= (COMMENTS + RECEIPTS + BOARD_CARDS) as u64,
        "the control must read every row, or the page's count proves nothing: {whole_rows}"
    );
    let expected = row_keys(&whole);
    let pin = whole.at_seq;
    let listing = whole.listing.as_ref().expect("a listing").token.clone();
    eprintln!("LISTING_CONTROL whole_board_payload_rows={whole_rows} cards={BOARD_CARDS}");

    // On the last page, so its move lands before any page holding it is read.
    let goes_private = expected[expected.len() - 2].clone();
    let goes_private_id = reader
        .id_for(WorkNodeKind::Card, &goes_private)
        .expect("id");
    let first_page = server
        .run_board_search(page_at(&listing, 0))
        .await
        .expect("the first page");

    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut withheld = 0;
    let mut moved = 0_u64;
    let mut offset = 0;
    let mut page_number = 0;
    while offset < expected.len() {
        let moving = expected[offset].clone();
        let write = async {
            let card = writer
                .node(&writer.id_for(WorkNodeKind::Card, &moving).expect("id"))
                .await
                .expect("the card");
            let column = if card.column.as_deref() == Some("done") {
                "backlog"
            } else {
                "done"
            };
            writer
                .move_card(&card, by(), column, &columns())
                .await
                .expect("a move during the page");
            writer
                .create_card(
                    NewCard {
                        key: format!("written-during-page-{page_number}"),
                        author: by(),
                        title: "written after the pin".to_owned(),
                        column: "backlog".to_owned(),
                        body: "must never appear".to_owned(),
                        to: Vec::new(),
                    },
                    &columns(),
                )
                .await
                .expect("a card during the page");
        };
        let before = reader.reader_payload_row_count().expect("counter");
        let started = Instant::now();
        let (page, ()) = tokio::join!(server.run_board_search(page_at(&listing, offset)), write);
        let page = page.expect("a page");
        let elapsed = started.elapsed();
        let rows = reader.reader_payload_row_count().expect("counter") - before;
        moved += 1;

        let text = text_of(&page);
        eprintln!(
            "LISTING_PAGE page={page_number} offset={offset} rows={} withheld={} \
             payload_rows={rows} text_chars={text} elapsed_ms={}",
            page.cards.len(),
            page.filtered.withheld,
            elapsed.as_millis()
        );
        assert_eq!(page.at_seq, pin, "page {page_number} reads at the pin");
        assert!(
            text < TEXT_BOUND,
            "page {page_number} is {text} characters, over {TEXT_BOUND}"
        );
        assert!(
            rows <= PAGE_ROWS + moved,
            "page {page_number} mapped {rows} rows: a page holds {PAGE_ROWS}, and each of the \
             {moved} moves since the pin closes one row; the whole board mapped {whole_rows}"
        );
        for key in row_keys(&page) {
            *seen.entry(key).or_default() += 1;
        }
        withheld += page.filtered.withheld;

        if page_number == 0 {
            let card = writer.node(&goes_private_id).await.expect("the card");
            writer
                .move_card(&card, by(), PRIVATE, &columns())
                .await
                .expect("goes private");
            moved += 1;
        }
        offset += PAGE as usize;
        page_number += 1;
    }

    assert_eq!(withheld, 1, "the one card gone private is counted");
    assert!(!seen.contains_key(&goes_private), "and is not shown");
    let want: BTreeMap<String, usize> = expected
        .iter()
        .filter(|key| **key != goes_private)
        .map(|key| (key.clone(), 1))
        .collect();
    assert_eq!(seen, want, "every other card exactly once, and no other");

    let again = server
        .run_board_search(page_at(&listing, 0))
        .await
        .expect("the first page again");
    assert_eq!(
        serde_json::to_value(&again.cards).expect("wire"),
        serde_json::to_value(&first_page.cards).expect("wire"),
        "a page reads the same after every write"
    );
}

/// The same page on a board half the size maps as many rows: exactly the page. This
/// counts mapped rows and nothing else; the module's list says what guards the rest.
#[tokio::test]
async fn a_page_maps_only_its_own_rows_on_a_smaller_board() {
    let SettledBoard {
        dir: _dir,
        path,
        work,
        ..
    } = settled_board_of(BoardSize {
        cards: SMALLER_BOARD_CARDS,
        title_chars: Some(TITLE_CHARS),
    })
    .await;
    let server = server_over(&path, work).await;
    let reader = server.work_graph().expect("work graph");
    let first = server
        .run_board_search(BoardSearchParams {
            limit: Some(PAGE),
            ..BoardSearchParams::default()
        })
        .await
        .expect("a first page");
    let listing = first.listing.as_ref().expect("a listing").token.clone();
    let before = reader.reader_payload_row_count().expect("counter");
    let started = Instant::now();
    let page = server
        .run_board_search(page_at(&listing, PAGE as usize))
        .await
        .expect("a page");
    let rows = reader.reader_payload_row_count().expect("counter") - before;
    eprintln!(
        "LISTING_PAGE_SMALLER cards={SMALLER_BOARD_CARDS} rows={} payload_rows={rows} \
         elapsed_ms={}",
        page.cards.len(),
        started.elapsed().as_millis()
    );
    assert_eq!(page.cards.len(), PAGE as usize);
    assert_eq!(rows, PAGE_ROWS, "exactly the page's rows at this size too");
}
