//! Showing one card reads the card and what hangs on it, never the whole
//! board. What it reads from `work.db` grows with the card's own column, one
//! small order row per card there, and, when a pending decision moves this
//! card, with the column the decision sends it to; it does not grow with the
//! rest of the board, nor with pending decisions that cannot change what the
//! card shows. What it answers is what the board read shows.

use std::sync::Arc;

use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{DeclaredColumns, NewCard, WorkGraph, WorkNodeKind};

use super::{CallCount, author, counted_work, node, seed_board, seeded_boards, seeded_settings};
use crate::work_board::{
    BoardView, card_in, kanban_board, kanban_card, kanban_card_now, name_tagged_free,
    name_tagged_run, settings_requests_now,
};

/// What one read took from the store: storage calls, whole-graph scans,
/// payload rows decoded and the small order rows of the columns it placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Taken {
    calls: usize,
    scans: usize,
    rows: u64,
    order_rows: usize,
}

async fn taken<T>(
    spy: &CallCount,
    store: &SqliteStorage,
    read: impl std::future::Future<Output = T>,
) -> (T, Taken) {
    spy.take();
    spy.take_scans();
    spy.order_rows.store(0, std::sync::atomic::Ordering::SeqCst);
    let before = store.reader_payload_row_count();
    let out = read.await;
    let (calls, _) = spy.take();
    let taken = Taken {
        calls,
        scans: spy.take_scans(),
        rows: store.reader_payload_row_count() - before,
        order_rows: spy.order_rows.swap(0, std::sync::atomic::Ordering::SeqCst),
    };
    (out, taken)
}

fn limits() -> hylla_work::WorkLimits {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"),
    );
    hylla_work::WorkLimits::resolve(&cascade).expect("limits")
}

/// A settings request on `card` that `settings.db` has decided while
/// `work.db` holds no answer to it: a decision pending, which every read
/// lays over the board. `setting` names the probe setting it asks to change.
async fn decide_ahead(
    work: &WorkGraph,
    settings: &SettingsDb,
    card: &NodeId,
    setting: &str,
    approve: bool,
) {
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set(&format!("probe.{setting}"), &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let question = work
        .ask_settings(
            card,
            hylla_work::NewQuestion {
                key: format!("ask-{setting}"),
                author: author("orchestrator"),
                title: format!("Approve changing {setting}?"),
                body: "One setting.".into(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            hylla_work::AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits(),
        )
        .await
        .expect("ask");
    let decision = if approve {
        hylla_settings::SettingsDecision::Approve
    } else {
        hylla_settings::SettingsDecision::Deny { comment: None }
    };
    settings
        .settings_request_decide(question.id.as_str(), decision, &changes)
        .await
        .expect("record the decision only");
}

/// What one card's read takes on one board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Opened {
    /// [`kanban_card`]: no settings, so no decision is laid over it.
    card: Taken,
    /// [`kanban_card_now`] while no decision is pending.
    now: Taken,
    /// [`kanban_card_now`] once a decision is pending on another card.
    decided: Taken,
}

/// A board of `cards` cards: the opened card in `todo` with a comment and
/// two cards beside it, and every other card in `others`. Read by a graph
/// that holds no board yet, as the first open after a start reads it; then
/// read again once a decision is pending on one of the other cards.
async fn open_on_a_board_of(cards: usize, others: &str) -> Opened {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStorage::open_local_as(
            dir.path().join("work.db"),
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .unwrap(),
    );
    // Match the on-disk board opened by hylla_work::open_sqlite_at.
    store.use_write_ahead_log().await.expect("work.db WAL");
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
    let mut far = None;
    for i in 3..cards {
        let made = writer
            .create_card(card(format!("far-{i}"), others), &columns)
            .await
            .unwrap();
        far.get_or_insert(made.id);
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
    let far = far.expect("a card beside the opened one's column");
    decide_ahead(&writer, &settings, &far, "far", true).await;
    let reader = WorkGraph::from_storage(spy.clone()).await.unwrap();
    let (read, decided_taken) = taken(
        &spy,
        &store,
        kanban_card_now(&reader, &settings, opened.id.as_str()),
    )
    .await;
    assert!(
        read.unwrap().free_card.is_some(),
        "{cards} cards: read with a decision pending"
    );
    Opened {
        card: card_taken,
        now: now_taken,
        decided: decided_taken,
    }
}

/// One card's read never scans the board, and its calls and payload rows do
/// not grow with it. Cards in other columns cost it nothing, with or without a
/// decision pending on another card: that decision cannot move this card. Its
/// own column costs one small order row per card: the numbers below pin it, so
/// a change is seen.
#[tokio::test]
async fn one_card_read_grows_with_its_column_alone() {
    let cases = [
        ("ten cards", 10, "done"),
        ("a thousand cards in other columns", 1_000, "done"),
        ("a thousand cards in its own column", 1_000, "todo"),
    ];
    let mut seen = Vec::new();
    for (name, cards, others) in cases {
        let opened = open_on_a_board_of(cards, others).await;
        eprintln!("ONE_CARD_READ {name}: {opened:?}");
        seen.push((name, opened));
    }
    for (name, opened) in &seen {
        for (read, taken) in [
            ("kanban_card", opened.card),
            ("kanban_card_now", opened.now),
            ("kanban_card_now, decided", opened.decided),
        ] {
            assert_eq!(taken.scans, 0, "{name}: {read} scans the board");
        }
    }
    let (small, ten) = seen[0];
    let (_, elsewhere) = seen[1];
    let (_, own) = seen[2];
    assert_eq!(
        elsewhere, ten,
        "a thousand cards in other columns against {small}: the read grows \
         with the board"
    );
    // What the read costs, by case: a change here changes what opening a
    // card costs.
    let pinned: [(&str, Opened); 3] = [
        ("ten cards", ten),
        ("a thousand cards in other columns", elsewhere),
        ("a thousand cards in its own column", own),
    ];
    let expected: [(&str, Opened); 3] = EXPECTED_COST;
    assert_eq!(pinned, expected, "what opening one card costs");
}

const fn cost(calls: usize, rows: u64, order_rows: usize) -> Taken {
    Taken {
        calls,
        scans: 0,
        rows,
        order_rows,
    }
}

/// What opening one card costs on each board of
/// [`one_card_read_grows_with_its_column_alone`]. The order rows are each card
/// of the opened card's column (3, or 1,000). With settings, the open requests
/// cost one call, and the edges that name their cards one more once any is
/// open. On the first two boards the decided card sits in `done`, the column
/// its decision sends it to, which never holds the opened card: the decision
/// cannot move the opened card, so only that edge read is added, and no row of
/// the decision or of `done` is read, however many cards sit there. On the
/// third the decided card shares the opened card's column, so the decision is
/// read in full: the edge read, then its request's reads (3 calls: the edge
/// read already holds its card) and 2 payload rows. A decided card whose order row is read costs no read of its
/// facts.
const EXPECTED_COST: [(&str, Opened); 3] = [
    (
        "ten cards",
        Opened {
            card: cost(20, 4, 3),
            now: cost(24, 4, 3),
            decided: cost(25, 4, 3),
        },
    ),
    (
        "a thousand cards in other columns",
        Opened {
            card: cost(20, 4, 3),
            now: cost(24, 4, 3),
            decided: cost(25, 4, 3),
        },
    ),
    (
        "a thousand cards in its own column",
        Opened {
            card: cost(20, 4, 1_000),
            now: cost(24, 4, 1_000),
            decided: cost(28, 6, 1_000),
        },
    ),
];

/// What opening a card of `todo` takes while `pending` decisions are held on
/// cards of `doing`: each sends its card to `done`, a column that does not
/// hold the opened card, so none of them can change what the opened card
/// shows. Every card of the board still reads as the whole board shows it.
async fn open_beside_decisions(pending: usize) -> Taken {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStorage::open_local_as(
            dir.path().join("work.db"),
            hylla_storage_sqlite::StoreRole::Work,
        )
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
    for i in 0..2 {
        writer
            .create_card(card(format!("near-{i}"), "todo"), &columns)
            .await
            .unwrap();
    }
    let settings = seeded_settings().await;
    for i in 0..pending {
        let far = writer
            .create_card(card(format!("far-{i}"), "doing"), &columns)
            .await
            .unwrap();
        decide_ahead(&writer, &settings, &far.id, &format!("far{i}"), i % 2 == 0).await;
    }
    let reader = WorkGraph::from_storage(spy.clone()).await.unwrap();
    let (read, taken) = taken(
        &spy,
        &store,
        kanban_card_now(&reader, &settings, opened.id.as_str()),
    )
    .await;
    assert!(read.unwrap().free_card.is_some(), "{pending}: read now");
    let case = format!("{pending} decisions on cards of another column");
    assert_every_card_now_as_the_board(&writer, &spy, &settings, &case).await;
    taken
}

/// Decisions pending on cards of another column, which they send to a column
/// that does not hold the opened card, cost its read nothing: one, five and
/// twenty such decisions cost what one does. None pending skips the read of
/// which card each request is on, so it costs a call less.
#[tokio::test]
async fn one_card_read_does_not_grow_with_decisions_that_cannot_move_it() {
    let mut seen = Vec::new();
    for pending in [0, 1, 5, 20] {
        let opened = open_beside_decisions(pending).await;
        eprintln!("ONE_CARD_READ_BESIDE {pending}: {opened:?}");
        assert_eq!(opened.scans, 0, "{pending}: the read scans the board");
        seen.push((pending, opened));
    }
    let (_, one) = seen[1];
    for (pending, opened) in &seen[2..] {
        assert_eq!(
            *opened, one,
            "{pending} decisions on other cards against one: the read grows with them"
        );
    }
    assert_eq!(
        seen, EXPECTED_BESIDE_DECISIONS,
        "what opening one card costs"
    );
}

/// What opening one card costs in
/// [`one_card_read_does_not_grow_with_decisions_that_cannot_move_it`], by the
/// decisions pending on cards of another column. Each such decision costs its
/// request's id and the edge that names its card, which two reads take for all
/// of them, and no payload row.
const EXPECTED_BESIDE_DECISIONS: [(usize, Taken); 4] = [
    (0, cost(17, 3, 3)),
    (1, cost(18, 3, 3)),
    (5, cost(18, 3, 3)),
    (20, cost(18, 3, 3)),
];

/// What [`seed_cases`] adds to a seeded board, by the case it makes.
struct Cases {
    /// Each case's name and the card that shows it.
    named: Vec<(&'static str, NodeId)>,
}

/// Adds to a board [`seed_board`] made the cases its seed lacks, through the
/// app's own writes: a card a pending decision moves out of its column, so
/// its column loses a card and the decided column gains one; a pinned card a
/// decision moves; a pinned card in a column and in the decided column; a
/// saved manual order of a column; a card linking another card; and a card
/// that has both a parent and a child.
async fn seed_cases(work: &WorkGraph, settings: &SettingsDb) -> Cases {
    let columns = DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    let board = hylla_work::Board::new(work, settings);
    let by = author("developer");
    let make = |key: &str, column: &str| NewCard {
        key: key.to_owned(),
        author: author("orchestrator"),
        title: format!("Case {key}"),
        column: column.to_owned(),
        body: format!("The case {key}."),
        to: Vec::new(),
    };
    let mut ids = std::collections::BTreeMap::new();
    for (key, column) in [
        ("x-pinned", "todo"),
        ("x-moved", "todo"),
        ("x-stay", "todo"),
        ("x-pinned-ask", "doing"),
        ("x-done-pinned", "done"),
        ("x-into", "done"),
    ] {
        let card = work.create_card(make(key, column), &columns).await.unwrap();
        ids.insert(key, card.id);
    }
    for key in ["x-pinned", "x-pinned-ask", "x-done-pinned"] {
        let card = work.node(&ids[key]).await.unwrap();
        board.pin(&card, &by, true).await.unwrap();
    }
    let stay = work.node(&ids["x-stay"]).await.unwrap();
    board.place(&stay, &by, "todo", Some(3)).await.unwrap();
    let (linking, _) = work
        .create_card_with_links(
            NewCard {
                body: "[stay](./ref/stay)".into(),
                ..make("x-link", "doing")
            },
            &columns,
            Vec::new(),
            hylla_work::ItemLinks {
                links: vec![hylla_work::NewLink {
                    key: "stay".to_owned(),
                    target: hylla_work::NewLinkTarget::Card(ids["x-stay"].clone()),
                }],
                names: settings.board_names().await.unwrap(),
            },
        )
        .await
        .unwrap();
    // Card 8 is under card 5 in the seed; card 12 goes under card 8, so card 8
    // has a parent and a child.
    let card_id = |n: usize| {
        work.id_for(WorkNodeKind::Card, &format!("card-{n}"))
            .unwrap()
    };
    let child = work.node(&card_id(12)).await.unwrap();
    work.reparent_card(
        &child,
        Some(&card_id(8)),
        hylla_work::ChangeLine {
            author: by.clone(),
            body: "Put under another card.".into(),
            change: hylla_work::BoardChange::Pinned,
            to: Vec::new(),
        },
    )
    .await
    .unwrap();
    decide_ahead(work, settings, &ids["x-moved"], "moved", true).await;
    decide_ahead(work, settings, &ids["x-pinned-ask"], "pinned_ask", false).await;
    Cases {
        named: vec![
            ("a pending decision moves this card", ids["x-moved"].clone()),
            (
                "a pending decision moves this pinned card",
                ids["x-pinned-ask"].clone(),
            ),
            (
                "a pending decision moves another card out of its column",
                ids["x-stay"].clone(),
            ),
            (
                "a pending decision moves a card into its column",
                ids["x-into"].clone(),
            ),
            (
                "a pinned card in the decided column",
                ids["x-done-pinned"].clone(),
            ),
            ("a pinned card in its column", ids["x-pinned"].clone()),
            ("a saved manual order of its column", ids["x-stay"].clone()),
            ("a card-to-card link", linking.id),
            ("a parent and a child", card_id(8)),
        ],
    }
}

/// Every card, read alone by a graph that holds no board, answers exactly as
/// the whole board's view of it does, with and without the decisions of
/// `settings.db`: each named case of [`seed_cases`] and every other card.
#[tokio::test]
async fn one_card_read_by_id_answers_as_the_board_view() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 60, dir.path()).await;
    let settings = seeded_settings().await;
    let cases = seed_cases(&work, &settings).await;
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
    for (name, id) in &cases.named {
        assert!(ids.iter().any(|i| i == id.as_str()), "{name}: on the board");
    }
    let whole = BoardView::read(&work).await.unwrap();
    let whole_now = BoardView::read_now(&work, &settings).await.unwrap();
    let shown_card = |read: crate::dto::KanbanCardRead| read.free_card.expect("a free card");
    let case = |name: &str| {
        cases
            .named
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, id)| id.as_str().to_owned())
            .expect("a named case")
    };
    // Each case is what its name says on the whole board's view, so a seed
    // that stops making it fails here and not silently.
    let moved = case("a pending decision moves this card");
    let stored = shown_card(card_in(&whole, &moved).await.unwrap());
    let decided = shown_card(card_in(&whole_now, &moved).await.unwrap());
    assert_ne!(stored.column, decided.column, "the decision moves it");
    let stay = shown_card(
        card_in(&whole, &case("a saved manual order of its column"))
            .await
            .unwrap(),
    );
    assert_eq!(
        stay.column, stored.column,
        "it shares the moved card's column"
    );
    let into = shown_card(
        card_in(
            &whole,
            &case("a pending decision moves a card into its column"),
        )
        .await
        .unwrap(),
    );
    assert_eq!(
        into.column, decided.column,
        "the moved card enters its column"
    );
    let pinned = shown_card(
        card_in(&whole, &case("a pinned card in its column"))
            .await
            .unwrap(),
    );
    assert!(
        pinned.pinned && pinned.column == stay.column,
        "pinned beside it"
    );
    let linking = shown_card(card_in(&whole, &case("a card-to-card link")).await.unwrap());
    assert_eq!(linking.links.len(), 1, "it links a card");
    let parent = shown_card(
        card_in(&whole, &case("a parent and a child"))
            .await
            .unwrap(),
    );
    assert!(parent.parent.is_some(), "it is under a card");
    for id in &ids {
        let name = cases
            .named
            .iter()
            .filter(|(_, case)| case.as_str() == id)
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(", ");
        let alone = WorkGraph::from_storage(spy.clone()).await.unwrap();
        let read = kanban_card(&alone, id).await.unwrap();
        let shown = card_in(&whole, id).await.unwrap();
        assert_eq!(read, shown, "{id} {name}");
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
        assert_eq!(read, shown, "now: {id} {name}");
    }
}

/// Every card of `work`'s board, read alone by a graph that holds no board,
/// answers exactly as the whole board's view of it does with the decisions of
/// `settings` laid over both: the whole answer, card by card.
async fn assert_every_card_now_as_the_board(
    work: &WorkGraph,
    spy: &Arc<CallCount>,
    settings: &SettingsDb,
    case: &str,
) {
    let board = kanban_board(work, settings, None, None).await.unwrap();
    let mut ids: Vec<String> = board.free_cards.iter().map(|c| c.id.clone()).collect();
    ids.extend(board.cards.iter().map(|c| c.id.clone()));
    ids.extend(board.archived_cards.iter().map(|c| c.id.clone()));
    let archived = work.id_for(WorkNodeKind::Card, "card-49").unwrap();
    if !ids.iter().any(|id| id == archived.as_str()) {
        ids.push(archived.as_str().to_owned());
    }
    let whole_now = BoardView::read_now(work, settings).await.unwrap();
    let names = settings.board_names().await.unwrap();
    for id in &ids {
        let alone = WorkGraph::from_storage(spy.clone()).await.unwrap();
        let mut read = kanban_card_now(&alone, settings, id).await.unwrap();
        read.duties = None;
        read.duties_unreadable = None;
        let mut shown = card_in(&whole_now, id).await.unwrap();
        if let Some(card) = shown.card.as_mut() {
            settings_requests_now(work, settings, &mut card.questions)
                .await
                .unwrap();
            name_tagged_run(card, &names);
        }
        if let Some(card) = shown.free_card.as_mut() {
            settings_requests_now(work, settings, &mut card.questions)
                .await
                .unwrap();
            name_tagged_free(card, &names);
        }
        assert_eq!(read, shown, "{case}: {id}");
    }
}

/// Every card of a seeded board, read alone, answers as the whole board's view
/// of it under each shape of pending decision: a pinned and an unpinned card in
/// each column; a decision that moves a card into another column, so each card
/// is beside one leaving its column, entering its column or neither; one on a
/// pinned card; two at once; one on a card already in the decided column; one
/// into an empty column; and one on an archived card. A run's card takes no
/// settings request, so no decision is ever on one.
#[tokio::test]
async fn every_card_reads_as_the_board_under_each_decision() {
    let cases: [(&str, &[&str], bool); 6] = [
        ("a decision moves a card from doing", &["c-doing"], false),
        ("a decision moves a pinned card", &["p-todo"], false),
        ("two decisions at once", &["c-todo", "p-doing"], false),
        (
            "a decision on a card already in the decided column",
            &["c-done"],
            false,
        ),
        ("a decision into an empty column", &["c-doing"], true),
        ("a decision on an archived card", &["card-49"], false),
    ];
    let boards = seeded_boards(60, cases.len()).await;
    let columns = DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    for ((name, decide, into_empty), (_dir, work, spy)) in cases.iter().zip(&boards) {
        let settings = seeded_settings().await;
        let board = hylla_work::Board::new(work, &settings);
        for column in ["todo", "doing", "done"] {
            for (key, pinned) in [
                (format!("p-{column}"), true),
                (format!("c-{column}"), false),
            ] {
                let card = work
                    .create_card(
                        NewCard {
                            key: key.clone(),
                            author: author("orchestrator"),
                            title: format!("Case {key}"),
                            column: column.to_owned(),
                            body: format!("The case {key}."),
                            to: Vec::new(),
                        },
                        &columns,
                    )
                    .await
                    .unwrap();
                if pinned {
                    board.pin(&card, &author("developer"), true).await.unwrap();
                }
            }
        }
        let target = if *into_empty {
            settings
                .vocab_column_declare("shipped", 1030)
                .await
                .unwrap();
            settings
                .vocab_event_declare(
                    hylla_work::settings_request::DECIDED_EVENT,
                    "step",
                    Some("shipped"),
                )
                .await
                .unwrap();
            "shipped"
        } else {
            "done"
        };
        if *into_empty {
            let held = kanban_board(work, &settings, None, None).await.unwrap();
            assert!(
                held.free_cards.iter().all(|card| card.column != target),
                "{name}: {target} is empty before the decision"
            );
        }
        for (i, key) in decide.iter().enumerate() {
            let id = work.id_for(WorkNodeKind::Card, key).unwrap();
            decide_ahead(work, &settings, &id, &format!("case{i}"), i % 2 == 0).await;
        }
        // Each case is what its name says on the whole board's view.
        let whole_now = BoardView::read_now(work, &settings).await.unwrap();
        for key in decide.iter() {
            let id = work.id_for(WorkNodeKind::Card, key).unwrap();
            let shown = card_in(&whole_now, id.as_str())
                .await
                .unwrap()
                .free_card
                .expect("a free card");
            if key.starts_with("c-") || key.starts_with("p-") {
                assert_eq!(shown.column, target, "{name}: {key} shows in {target}");
                assert!(shown.position.is_some(), "{name}: {key} has a place there");
            } else {
                assert!(
                    shown.archived && shown.position.is_none(),
                    "{name}: {key} stays archived, with no place in a column"
                );
            }
        }
        assert_every_card_now_as_the_board(work, spy, &settings, name).await;
    }
}

/// A card's thread reads in the order it was written whether the card is read
/// alone or from the whole board: three comments, then a reparent line, a
/// move, an edit, a question with its answer and one more comment, compared
/// entry by entry.
#[tokio::test]
async fn a_thread_reads_in_write_order_alone_and_on_the_board() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    let settings = seeded_settings().await;
    let columns = DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    let make = |key: &str| NewCard {
        key: key.to_owned(),
        author: author("orchestrator"),
        title: format!("Card {key}"),
        column: "todo".to_owned(),
        body: format!("What {key} is about."),
        to: Vec::new(),
    };
    let parent = work.create_card(make("parent"), &columns).await.unwrap();
    let card = work.create_card(make("threaded"), &columns).await.unwrap();
    let on = || vec![(hylla_work::WorkEdgeKind::On, card.id.clone())];
    for c in 0..3 {
        work.create(
            node(WorkNodeKind::Comment, &format!("t-{c}"), "A comment."),
            &on(),
        )
        .await
        .unwrap();
    }
    work.reparent_card(
        &work.node(&card.id).await.unwrap(),
        Some(&parent.id),
        hylla_work::ChangeLine {
            author: author("developer"),
            body: "Put under another card.".into(),
            change: hylla_work::BoardChange::Pinned,
            to: Vec::new(),
        },
    )
    .await
    .unwrap();
    work.move_card(
        &work.node(&card.id).await.unwrap(),
        author("orchestrator"),
        "doing",
        &columns,
    )
    .await
    .unwrap();
    hylla_work::Board::new(&work, &settings)
        .edit(
            &work.node(&card.id).await.unwrap(),
            &author("orchestrator"),
            Some("A new title".into()),
            None,
            &limits(),
        )
        .await
        .unwrap();
    let question = work
        .create(node(WorkNodeKind::Question, "t-q", "Which way?"), &on())
        .await
        .unwrap();
    work.answer(&question, author("developer"), "This way.")
        .await
        .unwrap();
    work.create(node(WorkNodeKind::Comment, "t-last", "After."), &on())
        .await
        .unwrap();
    let alone = WorkGraph::from_storage(spy.clone()).await.unwrap();
    let read = kanban_card(&alone, card.id.as_str())
        .await
        .unwrap()
        .free_card
        .expect("read alone");
    let whole = BoardView::read(&work).await.unwrap();
    let shown = card_in(&whole, card.id.as_str())
        .await
        .unwrap()
        .free_card
        .expect("on the board");
    let ids = |entries: &[crate::dto::KanbanEntry]| {
        entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(read.comments.len(), 4, "every comment is in the thread");
    assert!(
        !read.history.is_empty(),
        "the reparent line is in the thread"
    );
    assert_eq!(ids(&read.comments), ids(&shown.comments), "comments");
    assert_eq!(ids(&read.history), ids(&shown.history), "history");
    assert_eq!(
        read.questions.iter().map(|q| &q.id).collect::<Vec<_>>(),
        shown.questions.iter().map(|q| &q.id).collect::<Vec<_>>(),
        "questions"
    );
    assert_eq!(read, shown, "the whole card");
}
