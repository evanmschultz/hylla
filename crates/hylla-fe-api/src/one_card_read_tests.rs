//! Showing one card reads the card and what hangs on it, never the whole
//! board: what it reads from `work.db` is the same on a board of ten cards and
//! of a thousand, and what it answers is what the board read shows.

use std::sync::Arc;

use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{DeclaredColumns, NewCard, WorkGraph, WorkNodeKind};

use super::{CallCount, author, counted_work, node, seed_board, seeded_settings};
use crate::work_board::{
    BoardView, card_in, kanban_board, kanban_card, kanban_card_now, name_tagged_free,
    name_tagged_run, settings_requests_now,
};

/// What one read took from the store: storage calls, whole-graph scans and
/// payload rows decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Taken {
    calls: usize,
    scans: usize,
    rows: u64,
}

async fn taken<T>(
    spy: &CallCount,
    store: &SqliteStorage,
    read: impl std::future::Future<Output = T>,
) -> (T, Taken) {
    spy.take();
    spy.take_scans();
    let before = store.reader_payload_row_count();
    let out = read.await;
    let (calls, _) = spy.take();
    let taken = Taken {
        calls,
        scans: spy.take_scans(),
        rows: store.reader_payload_row_count() - before,
    };
    (out, taken)
}

/// A board of `cards` cards: the opened card in `todo` with a comment and
/// two cards beside it, and every other card in `done`. Read by a graph that
/// holds no board yet, as the first open after a start reads it.
async fn open_on_a_board_of(cards: usize) -> (Taken, Taken) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .unwrap(),
    );
    Storage::ensure_schema(store.as_ref()).await.unwrap();
    // The spy does not pass the work schema call on.
    store.ensure_work_receipt_schema().await.unwrap();
    let spy = Arc::new(CallCount::new(store.clone()));
    let writer = WorkGraph::from_storage(spy.clone()).await.unwrap();
    let columns = DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    let card = |key: String, column: &str| NewCard {
        key,
        author: author("orchestrator"),
        title: "A short title".into(),
        column: column.into(),
        body: "What it is about.".into(),
        to: Vec::new(),
    };
    let opened = writer
        .create_card(card("opened".into(), "todo"), &columns)
        .await
        .unwrap();
    writer
        .create(
            node(WorkNodeKind::Comment, "on-opened", "A comment."),
            &[(hylla_work::WorkEdgeKind::On, opened.id.clone())],
        )
        .await
        .unwrap();
    for i in 0..2 {
        writer
            .create_card(card(format!("near-{i}"), "todo"), &columns)
            .await
            .unwrap();
    }
    for i in 3..cards {
        writer
            .create_card(card(format!("far-{i}"), "done"), &columns)
            .await
            .unwrap();
    }
    let settings = seeded_settings().await;
    // Each read is the first of its graph, so none rides on another's board.
    let reader = WorkGraph::from_storage(spy.clone()).await.unwrap();
    let (read, card_taken) = taken(&spy, &store, kanban_card(&reader, opened.id.as_str())).await;
    let read = read.unwrap().free_card.expect("the opened card");
    assert_eq!(read.comments.len(), 1, "{cards} cards: its thread is read");
    let reader = WorkGraph::from_storage(spy.clone()).await.unwrap();
    let (read, now_taken) = taken(
        &spy,
        &store,
        kanban_card_now(&reader, &settings, opened.id.as_str()),
    )
    .await;
    assert!(read.unwrap().free_card.is_some(), "{cards} cards: read now");
    (card_taken, now_taken)
}

#[tokio::test]
async fn one_card_reads_the_same_on_a_board_of_ten_and_of_a_thousand() {
    let cases = [("ten cards", 10), ("a thousand cards", 1_000)];
    let mut seen = Vec::new();
    for (name, cards) in cases {
        let (card, now) = open_on_a_board_of(cards).await;
        eprintln!("ONE_CARD_READ {name}: kanban_card {card:?}; kanban_card_now {now:?}");
        seen.push((name, card, now));
    }
    for (name, card, now) in &seen {
        assert_eq!(card.scans, 0, "{name}: kanban_card scans the board");
        assert_eq!(now.scans, 0, "{name}: kanban_card_now scans the board");
    }
    let (small, small_card, small_now) = seen[0];
    for (name, card, now) in &seen[1..] {
        assert_eq!(
            *card, small_card,
            "kanban_card on {name} against {small}: the read grows with the board"
        );
        assert_eq!(
            *now, small_now,
            "kanban_card_now on {name} against {small}: the read grows with the board"
        );
    }
}

/// Every card, read alone by a graph that holds no board, answers exactly as
/// the whole board's view of it does, with and without the decisions of
/// `settings.db`.
#[tokio::test]
async fn one_card_read_by_id_answers_as_the_board_view() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 60, dir.path()).await;
    let settings = seeded_settings().await;
    let board = kanban_board(&work, &settings, None, None).await.unwrap();
    let mut ids: Vec<String> = board.free_cards.iter().map(|c| c.id.clone()).collect();
    ids.extend(board.cards.iter().map(|c| c.id.clone()));
    ids.push(
        work.id_for(WorkNodeKind::Card, "card-49")
            .unwrap()
            .as_str()
            .to_owned(),
    );
    assert!(!board.cards.is_empty(), "a run's card is among them");
    let whole = BoardView::read(&work).await.unwrap();
    let whole_now = BoardView::read_now(&work, &settings).await.unwrap();
    for id in &ids {
        let alone = WorkGraph::from_storage(spy.clone()).await.unwrap();
        let read = kanban_card(&alone, id).await.unwrap();
        let shown = card_in(&whole, id).await.unwrap();
        assert_eq!(read, shown, "{id}");
        let alone = WorkGraph::from_storage(spy.clone()).await.unwrap();
        let mut read = kanban_card_now(&alone, &settings, id).await.unwrap();
        read.duties = None;
        read.duties_unreadable = None;
        let mut shown = card_in(&whole_now, id).await.unwrap();
        let names = settings.board_names().await.unwrap();
        if let Some(card) = shown.card.as_mut() {
            settings_requests_now(&work, &settings, &mut card.questions)
                .await
                .unwrap();
            name_tagged_run(card, &names);
        }
        if let Some(card) = shown.free_card.as_mut() {
            settings_requests_now(&work, &settings, &mut card.questions)
                .await
                .unwrap();
            name_tagged_free(card, &names);
        }
        assert_eq!(read, shown, "now: {id}");
    }
}
