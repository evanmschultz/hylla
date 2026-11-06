//! What the finder's mode picker costs. It asks what a search would offer on
//! mount and on every window focus, on the desktop and the phone, so that
//! answer must come from settings.db alone and never read the board.
//!
//! The real adapter counts payload rows only; edges, settings reads and
//! latency are not measured here.

#![cfg(feature = "work-board")]

#[path = "../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_fe_api::board_search::{BoardSearchRequest, board_search, board_search_offer};
use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings, SettingsDb};
use hylla_work::{Author, CardState, DeclaredColumns, NewCard, SearchMode, WorkGraph};

fn rows(work: &WorkGraph) -> u64 {
    work.reader_payload_row_count()
        .expect("real SQLite payload observer")
}

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    cascade
}

/// A declaration with meaning `on` or off. The deadline is wide because the
/// positive control searches a large board and the deadline is not the subject.
fn declared(on: bool) -> BoardSearchSettings {
    BoardSearchSettings {
        embeddings: on,
        embedding_model: on.then(|| "embed_board".to_owned()),
        similarity_threshold: on.then_some(0.3),
        keyword_weight: 1.0,
        vector_weight: 1.0,
        search_deadline_ms: Some(600_000),
    }
}

/// What the finder asked before it had its own offer: a search for one card.
fn old_offer() -> BoardSearchRequest {
    BoardSearchRequest {
        limit: Some(1),
        ..BoardSearchRequest::default()
    }
}

/// The finder's search with a filter on Waiting: the positive control. A card
/// is Waiting by every question on it, so this search must read the whole
/// board head (`compact_query` in hylla-work's search). A search with no
/// filter, or with whole words, reads only the cards it returns, so it would
/// show the observer a few rows and prove nothing about whether it sees a
/// whole-board read.
fn whole_board_search() -> BoardSearchRequest {
    BoardSearchRequest {
        limit: Some(1),
        states: Some(vec![CardState::Waiting]),
        ..BoardSearchRequest::default()
    }
}

/// The offer on a large board reads no work row, where a search that reads
/// the whole board reads every one, on the same observer.
#[tokio::test]
async fn the_search_offer_reads_no_work_row() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .board_search_set(&declared(false))
        .await
        .expect("declared");
    let cascade = cascade();

    let before = rows(work);
    let offer = board_search_offer(&settings, Some(&cascade))
        .await
        .expect("offer");
    let offer_rows = rows(work) - before;

    let before = rows(work);
    let searched = board_search(work, &settings, Some(&cascade), whole_board_search())
        .await
        .expect("search");
    let search_rows = rows(work) - before;

    eprintln!("offer payload rows: offer={offer_rows} whole_board_search={search_rows}");
    assert!(
        search_rows > big_board::COMMENTS as u64,
        "the observer must see the whole-board read the offer replaces"
    );
    assert_eq!(offer_rows, 0, "the offer read {offer_rows} work rows");
    assert_eq!(offer.modes, searched.modes);
}

async fn small_board(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    work.create_card(
        NewCard {
            key: "a".to_owned(),
            author: Author::new("person").expect("author"),
            title: "card a".to_owned(),
            column: "backlog".to_owned(),
            body: "kestrel".to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("card");
    work
}

/// The offer says what a search's own `modes` says, for meaning on and off,
/// on a host with and without its model declarations, and with no row.
#[tokio::test]
async fn the_offer_equals_a_searchs_modes_with_embeddings_on_and_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = small_board(&dir).await;
    let wired = cascade();
    let mut seen = Vec::new();
    for setting in [None, Some(false), Some(true)] {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        if let Some(on) = setting {
            settings
                .board_search_set(&declared(on))
                .await
                .expect("declared");
        }
        for host in [None, Some(&wired)] {
            let offer = board_search_offer(&settings, host).await.expect("offer");
            let searched = board_search(&work, &settings, host, old_offer())
                .await
                .expect("search");
            assert_eq!(
                offer.modes,
                searched.modes,
                "setting={setting:?} wired={}",
                host.is_some()
            );
            seen.push(offer.modes);
        }
    }
    // Meaning is offered only while it is on and the host holds its models.
    let words = || vec![SearchMode::Keyword];
    let expected = vec![
        words(),
        words(),
        words(),
        words(),
        words(),
        SearchMode::ALL.to_vec(),
    ];
    assert_eq!(seen, expected);
}

/// A stored row that does not read offers keyword alone, as a keyword search
/// reads past it, rather than refusing the finder (DL-627).
#[tokio::test]
async fn an_unreadable_setting_offers_keyword_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = small_board(&dir).await;
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({ "embeddings": true, "keyword_weight": 1.0 }),
        )
        .await
        .expect("a row no reader accepts");
    let wired = cascade();
    let offer = board_search_offer(&settings, Some(&wired))
        .await
        .expect("offer");
    let searched = board_search(&work, &settings, Some(&wired), old_offer())
        .await
        .expect("a keyword search reads past it");
    assert_eq!(offer.modes, vec![SearchMode::Keyword]);
    assert_eq!(offer.modes, searched.modes);
}
