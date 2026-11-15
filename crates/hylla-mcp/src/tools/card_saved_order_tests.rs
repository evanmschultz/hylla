//! Every board read gives `saved_order_index`, so a reply that counts no place still
//! orders any two cards of a column exactly as "Your order" does: pinned cards, then the
//! cards the column's saved order does not keep, each newest `updated_seq` first, then the
//! kept cards by their index; equal `updated_seq` by `node_id`. The field costs the
//! column's one saved-order row and nothing of any other card. A read of named cards
//! reads their facts and their threads in one batch each. On both board-file formats.
//! Card core-agent-read-returns-sort-key-not-counted-place-2026-11-13.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};

use super::big_board::SPREAD_COLUMNS;
use super::board_get_scoped_tests::{LARGE, SMALL, cost, sized_board};
use super::position_tests::{ASKED, ORCH, Rig, card, every, named, page};
use super::*;
use crate::testing::Faulty;

#[path = "card_saved_order_archived_tests.rs"]
mod archived_tests;

type Columns = BTreeMap<String, Vec<String>>;

/// Each column's cards, top first, ordered by the documented rule from the reply's own
/// fields: `pinned`, `saved_order_index`, `updated_seq` and `node_id`, and nothing else.
fn by_rule(cards: &[serde_json::Value]) -> Columns {
    sorted(cards, |card| {
        let index = card
            .get("saved_order_index")
            .and_then(serde_json::Value::as_i64);
        let newest = -card["updated_seq"].as_i64().expect("updated_seq");
        let (group, rank) = match (card["pinned"] == true, index) {
            (true, _) => (0, newest),
            (false, None) => (1, newest),
            (false, Some(index)) => (2, index),
        };
        (
            group,
            rank,
            card["node_id"].as_str().expect("node_id").to_owned(),
        )
    })
}

/// Each column's cards, top first, by their counted `position`.
fn by_position(cards: &[serde_json::Value]) -> Columns {
    sorted(cards, |card| {
        let position = card["position"].as_i64();
        let position = position.unwrap_or_else(|| panic!("an asked read places {card}"));
        (0, position, String::new())
    })
}

fn sorted(
    cards: &[serde_json::Value],
    key: impl Fn(&serde_json::Value) -> (u8, i64, String),
) -> Columns {
    let mut columns: BTreeMap<String, Vec<&serde_json::Value>> = BTreeMap::new();
    for shown in cards {
        if let Some(column) = shown["column"].as_str() {
            columns.entry(column.to_owned()).or_default().push(shown);
        }
    }
    columns
        .into_iter()
        .map(|(column, cards)| {
            let mut keyed: Vec<_> = cards.into_iter().map(|card| (key(card), card)).collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0));
            let keys = keyed.iter().map(|(_, card)| card["card_id"].as_str());
            (
                column,
                keys.map(|key| key.expect("key").to_owned()).collect(),
            )
        })
        .collect()
}

fn cards_of(reply: BoardOutput) -> Vec<serde_json::Value> {
    let reply = serde_json::to_value(reply).expect("json");
    reply["cards"].as_array().expect("cards").clone()
}

/// Every route's reply of every card on the board, by default and asking for places.
async fn routes(
    server: &HyllaServer,
) -> Vec<(&'static str, Vec<serde_json::Value>, Vec<serde_json::Value>)> {
    let keys: Vec<String> = server
        .run_board_get_whole(every(None))
        .await
        .expect("whole read")
        .cards
        .into_iter()
        .map(|card| card.card_id)
        .collect();
    let mut one_by_one = (Vec::new(), Vec::new());
    for key in &keys {
        for (asked, into) in [(None, &mut one_by_one.0), (ASKED, &mut one_by_one.1)] {
            let read = server
                .run_card_get(card(key, asked))
                .await
                .expect("card read");
            into.push(serde_json::to_value(read).expect("json"));
        }
    }
    let mut replies = vec![("card read", one_by_one.0, one_by_one.1)];
    for (route, default, asked) in [
        (
            "named",
            server.run_board_get(named(&keys, None)).await,
            server.run_board_get(named(&keys, ASKED)).await,
        ),
        (
            "page",
            server.run_board_get_scoped(page(None)).await,
            server.run_board_get_scoped(page(ASKED)).await,
        ),
        (
            "whole",
            server.run_board_get_whole(every(None)).await,
            server.run_board_get_whole(every(ASKED)).await,
        ),
    ] {
        replies.push((
            route,
            cards_of(default.expect("default read")),
            cards_of(asked.expect("asked read")),
        ));
    }
    replies
}

/// The scenes the rule must hold in. Each starts from the rig's `first` and `second` in
/// `backlog` and `other` in `ready`, then `third` in `backlog` and `fourth` in `ready`.
#[derive(Debug, Clone, Copy)]
enum Scene {
    /// No column was ever put in order.
    NeverOrdered,
    /// `first` placed at 1: `third`, `first`, `second`, though `first` is newest.
    Placed,
    /// As `Placed`, then a comment on the kept `second`, which brings it back on top.
    ActiveAfterPlacement,
    /// `second` pinned, then `first` placed: the saved order lists the pinned card.
    PinnedAndListed,
    /// As `Placed`, then `first` moved out to `ready`, which rewrites `backlog`'s order.
    MovedOut,
    /// As `Placed`, then `third` archived and `second` placed in `ready`: `backlog`'s
    /// saved order may list cards no longer in it.
    ListsCardsGone,
    /// As `Placed`, then all four of `second`, `third`, `other` and `fourth` written in
    /// one write, so each pair shares an `updated_seq`.
    OneWrite,
}

const SCENES: [Scene; 7] = [
    Scene::NeverOrdered,
    Scene::Placed,
    Scene::ActiveAfterPlacement,
    Scene::PinnedAndListed,
    Scene::MovedOut,
    Scene::ListsCardsGone,
    Scene::OneWrite,
];

impl Scene {
    async fn lay(self, rig: &Rig) {
        let server = &rig.server;
        create(server, "third", "backlog").await;
        create(server, "fourth", "ready").await;
        match self {
            Self::NeverOrdered => {}
            Self::PinnedAndListed => {
                pin(server, "second").await;
                place(server, "first", "backlog", Some(1)).await;
            }
            _ => place(server, "first", "backlog", Some(1)).await,
        }
        match self {
            Self::ActiveAfterPlacement => comment(server, "second").await,
            Self::MovedOut => place(server, "first", "ready", None).await,
            Self::ListsCardsGone => {
                archive(server, "third").await;
                place(server, "second", "ready", Some(0)).await;
            }
            Self::OneWrite => {
                let ids = ["second", "third", "other", "fourth"].map(|key| card_id(server, key));
                rewrite_rows(&rig.faulty.inner, &ids.map(|id| (id, None))).await;
            }
            _ => {}
        }
    }

    /// The order `position` must show for `backlog`, where the scene fixes it.
    fn backlog(self) -> Option<[&'static str; 3]> {
        match self {
            Self::Placed => Some(["third", "first", "second"]),
            Self::ActiveAfterPlacement | Self::OneWrite => Some(["second", "third", "first"]),
            Self::PinnedAndListed => Some(["second", "first", "third"]),
            _ => None,
        }
    }
}

/// Sorting each column's cards by the default reply's own fields gives the order the
/// counted `position` gives, on every route, in every scene: a column never put in
/// order, a placement, activity on a kept card, a pinned card the saved order lists, a
/// move out that rewrites the order, an order listing cards gone from the column, and
/// cards written in one write. A read that asks carries the same `saved_order_index`.
/// A pinned card the saved order lists has none, which sorting alone cannot show, as
/// pinned cards sort first either way: this catches a rule that keeps a pinned card.
/// On both board-file formats.
#[tokio::test]
async fn the_default_reply_orders_every_column_as_position_does_on_every_route() {
    for format in BOARD_FORMATS {
        for scene in SCENES {
            let rig = Rig::new(format).await;
            scene.lay(&rig).await;
            if let Scene::PinnedAndListed = scene {
                let listed = lists(&rig.server, "backlog", "second").await;
                assert!(listed, "{format}: control, the order lists the pinned card");
            }
            for (route, default, asked) in routes(&rig.server).await {
                let placed = by_position(&asked);
                let what = format!("{format} {scene:?} {route}");
                assert_eq!(by_rule(&default), placed, "{what}: {default:?}");
                assert_eq!(by_rule(&asked), placed, "{what}, asked");
                if let Some(expected) = scene.backlog() {
                    assert_eq!(placed["backlog"], expected, "{what}: control");
                }
                if let Scene::PinnedAndListed = scene {
                    let of = |key: &str| default.iter().find(|c| c["card_id"] == key).expect(key);
                    let (pinned, listed) = (of("second"), of("first"));
                    assert_eq!(pinned["pinned"], true, "{what}: control, {pinned}");
                    assert_eq!(pinned.get("saved_order_index"), None, "{what}: {pinned}");
                    assert!(listed.get("saved_order_index").is_some(), "{what}: control");
                }
                let indexed = default
                    .iter()
                    .filter(|c| c.get("saved_order_index").is_some());
                match scene {
                    Scene::NeverOrdered => assert_eq!(indexed.count(), 0, "{what}"),
                    _ => assert!(indexed.count() > 0, "{what}: control, a card is kept"),
                }
            }
        }
    }
}

/// A default read reads each touched column's saved-order row once, however many cards
/// it returns, and no column's order (`work_card_orders_in`). A card read reads no other
/// card's row; the control is that reading that other card does read it.
#[tokio::test]
async fn a_default_read_reads_each_columns_saved_order_row_once_and_no_other_card() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        create(server, "fourth", "ready").await;
        // Each card goes from the bottom of its column to the top.
        place(server, "first", "backlog", Some(0)).await;
        place(server, "other", "ready", Some(0)).await;
        let backlog = order_row(server, "backlog").await;
        let ready = order_row(server, "ready").await;
        let second = card_id(server, "second");
        let keys: Vec<String> = ["first", "second", "other", "fourth"]
            .map(String::from)
            .into();
        let faulty = &rig.faulty;
        let (read, rows) =
            row_reads(faulty, &backlog, server.run_card_get(card("first", None))).await;
        let first = read.expect("card read");
        assert_eq!(
            rows, 1,
            "{format}: the card read reads its column's order row once"
        );
        assert!(
            first.saved_order_index.is_some(),
            "{format}: control, {first:?}"
        );
        let (_, rows) = row_reads(faulty, &ready, server.run_card_get(card("first", None))).await;
        assert_eq!(
            rows, 0,
            "{format}: the card read reads another column's row"
        );
        let (_, rows) = row_reads(faulty, &second, server.run_card_get(card("first", None))).await;
        assert_eq!(rows, 0, "{format}: the card read reads another card's row");
        let (_, rows) = row_reads(faulty, &second, server.run_card_get(card("second", None))).await;
        assert!(
            rows > 0,
            "{format}: control, reading the card reads its row"
        );
        for row in [&backlog, &ready] {
            let (read, rows) =
                row_reads(faulty, row, server.run_board_get(named(&keys, None))).await;
            read.expect("named read");
            assert_eq!(rows, 1, "{format}: the named read reads {row} once");
            let (read, rows) =
                row_reads(faulty, row, server.run_board_get_scoped(page(None))).await;
            read.expect("page");
            assert_eq!(rows, 1, "{format}: the page reads {row} once");
        }
        faulty.order_reads.store(0, SeqCst);
        server
            .run_card_get(card("first", None))
            .await
            .expect("card read");
        server
            .run_board_get(named(&keys, None))
            .await
            .expect("named read");
        server.run_board_get_scoped(page(None)).await.expect("page");
        assert_eq!(
            faulty.order_reads.load(SeqCst),
            0,
            "{format}: a default read read an order"
        );
    }
}

/// Payload rows and VM steps of one read, run once first to warm.
async fn measured<T, Fut>(server: &HyllaServer, read: impl Fn() -> Fut) -> (u64, u64)
where
    Fut: std::future::Future<Output = Result<T, CardToolError>>,
{
    read().await.expect("warm");
    let (out, rows, steps) = cost(server, read()).await;
    out.expect("measured read");
    (rows, steps)
}

/// The default card read and named read of twenty, and the card read that asks, on a
/// board of `cards` whose spread columns were each put in order by hand.
async fn ordered_reads(cards: usize, format: BoardFormat) -> [(u64, u64); 3] {
    let (dir, server) = sized_board(cards, format).await;
    put_in_order_by_hand(dir.path(), &server).await;
    let server = &server;
    let keys: Vec<String> = cards_of(server.run_board_get_scoped(page(None)).await.expect("page"))
        .iter()
        .map(|card| card["card_id"].as_str().expect("key").to_owned())
        .collect();
    assert_eq!(keys.len(), 20, "control: a page of twenty");
    let (key, keys) = (&keys[0], &keys);
    let reads = [
        measured(server, move || server.run_card_get(card(key, None))).await,
        measured(server, move || server.run_board_get(named(keys, None))).await,
        measured(server, move || server.run_card_get(card(key, ASKED))).await,
    ];
    println!("{format} {cards} cards put in order by hand: {reads:?}");
    reads
}

/// With every spread column put in order by hand, so each saved-order row lists all of
/// its column's cards, a default card read and a default read of twenty named cards cost
/// the same payload rows and VM steps on 500 cards and on 3,500. What grows is the bytes
/// of each saved-order row read, one row per touched column, which neither counter sees.
/// The card read that asks is the control: it reads its column, which grows.
#[tokio::test]
async fn a_default_read_costs_the_same_on_any_board_size_with_columns_put_in_order() {
    for format in BOARD_FORMATS {
        let [small_card, small_named, small_asked] = ordered_reads(SMALL, format).await;
        let [large_card, large_named, large_asked] = ordered_reads(LARGE, format).await;
        assert!(
            large_asked.1 > small_asked.1,
            "{format}: control, asking reads the column"
        );
        assert_eq!(small_card, large_card, "{format}: a default card read");
        assert_eq!(
            small_named, large_named,
            "{format}: a default named read of twenty"
        );
    }
}

/// The whole-board read counts no order unless asked: with a column's saved-order row
/// damaged, a default read of the other columns succeeds, and the same read that asks
/// refuses, as does a default read of the damaged column, which needs that row.
#[tokio::test]
async fn the_whole_board_read_counts_no_order_unless_asked() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        create(server, "fourth", "ready").await;
        place(server, "other", "ready", Some(0)).await;
        let ready = order_row(server, "ready").await;
        rewrite_rows(&rig.faulty.inner, &[(ready, Some("{"))]).await;
        let in_backlog = |include_position| BoardGetParams {
            columns: Some(vec!["backlog".to_owned()]),
            include_position,
            ..BoardGetParams::default()
        };
        let shown = server.run_board_get_whole(in_backlog(None)).await;
        assert_eq!(
            shown.expect("a default read of backlog").cards.len(),
            2,
            "{format}"
        );
        let asked = server.run_board_get_whole(in_backlog(ASKED)).await;
        assert!(
            asked.is_err(),
            "{format}: control, the asked read counts every column"
        );
        let in_ready = BoardGetParams {
            columns: Some(vec!["ready".to_owned()]),
            ..BoardGetParams::default()
        };
        let damaged = server.run_board_get_whole(in_ready).await;
        assert!(
            damaged.is_err(),
            "{format}: control, the row is read when needed"
        );
    }
}

/// A default read of a card a settings decision has moved, its answer not yet on the
/// board, shows the decided column on every route, and gives it no `saved_order_index`,
/// though the saved order of the column it leaves still keeps it: only `position` places
/// it. Asking places it on top of that column.
#[tokio::test]
async fn a_default_read_of_a_decided_card_shows_the_decided_column() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        // Placed after the question is asked, so the saved order keeps it; the question
        // brought it to the top, so 1 is a new place.
        let placed = place(server, "first", "backlog", Some(1));
        decided_question_after(server, "first", placed).await;
        let second = server
            .run_card_get(card("second", None))
            .await
            .expect("read");
        assert!(
            second.saved_order_index.is_some(),
            "{format}: control, backlog is kept"
        );
        for (route, default, asked) in routes(server).await {
            let moved = |cards: &[serde_json::Value]| {
                cards
                    .iter()
                    .find(|c| c["card_id"] == "first")
                    .expect("first")
                    .clone()
            };
            let (default, asked) = (moved(&default), moved(&asked));
            assert_eq!(default["column"], "done", "{format} {route}: {default}");
            assert_eq!(default.get("saved_order_index"), None, "{format} {route}");
            assert_eq!(asked["column"], "done", "{format} {route}, asked");
            assert_eq!(asked["position"], 0, "{format} {route}, asked: {asked}");
        }
    }
}

/// The rule: a read that counts no place fails only on rows it reads. A damaged card in
/// the column stops no default card read or named read of another card there; the same
/// read that asks reads every card of the column and refuses.
#[tokio::test]
async fn a_damaged_card_in_the_column_stops_only_the_reads_that_count_places() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        let bad = card_id(server, "second");
        rewrite_rows(
            &rig.faulty.inner,
            &[(bad, Some(r#"{"column":"backlog","pinned":1}"#))],
        )
        .await;
        let keys = ["first".to_owned()];
        server
            .run_card_get(card("first", None))
            .await
            .expect("a default card read");
        server
            .run_board_get(named(&keys, None))
            .await
            .expect("a default named read");
        let asked = server.run_card_get(card("first", ASKED)).await;
        assert!(asked.is_err(), "{format}: control, the card read that asks");
        let asked = server.run_board_get(named(&keys, ASKED)).await;
        assert!(
            asked.is_err(),
            "{format}: control, the named read that asks"
        );
    }
}

/// Twenty named cards cost what one does in statements: one facts read, and one batch of
/// thread reads, not one of each a card. The reply is what the whole-board read gives
/// those cards, by default and asking. A damaged card among them refuses the read just
/// as naming it alone does.
#[tokio::test]
async fn a_named_read_reads_its_cards_in_one_batch_and_as_the_whole_board_does() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        let faulty = &rig.faulty;
        let mut statements = Vec::new();
        for keys in [vec!["first"], vec!["first", "second", "other"]] {
            let keys: Vec<String> = keys.into_iter().map(String::from).collect();
            faulty.facts_reads.store(0, SeqCst);
            faulty.id_reads.store(0, SeqCst);
            server
                .run_board_get(named(&keys, None))
                .await
                .expect("named read");
            statements.push((
                faulty.facts_reads.load(SeqCst),
                faulty.id_reads.load(SeqCst),
            ));
        }
        assert!(
            statements[0].0 > 0,
            "{format}: control, the counter sees facts reads"
        );
        assert!(
            statements[0].1 > 0,
            "{format}: control, the counter sees row reads"
        );
        assert_eq!(statements[0], statements[1], "{format}: one card and three");

        let keys: Vec<String> = ["first", "second", "other"].map(String::from).into();
        for asked in [None, ASKED] {
            let whole = cards_of(
                server
                    .run_board_get_whole(every(asked))
                    .await
                    .expect("whole"),
            );
            let by_name = cards_of(
                server
                    .run_board_get(named(&keys, asked))
                    .await
                    .expect("named"),
            );
            let mut expected: Vec<serde_json::Value> = whole
                .into_iter()
                .filter(|c| keys.iter().any(|key| c["card_id"] == key.as_str()))
                .collect();
            expected.sort_by(|a, b| a["node_id"].as_str().cmp(&b["node_id"].as_str()));
            assert_eq!(by_name, expected, "{format}, asked {asked:?}");
        }

        let bad = card_id(server, "second");
        rewrite_rows(&rig.faulty.inner, &[(bad, Some("{"))]).await;
        let alone = server
            .run_board_get(named(&["second".to_owned()], None))
            .await;
        let among = server.run_board_get(named(&keys, None)).await;
        let (alone, among) = (alone.expect_err("alone"), among.expect_err("among"));
        assert_eq!(format!("{among:?}"), format!("{alone:?}"), "{format}");
    }
}

/// Puts each spread column of a `sized_board` in order by hand: one move with a
/// position of its lowest-id card, which saves every card of the column in its one
/// saved-order row. The declarations live in `dir`, which the board's owner removes.
pub(super) async fn put_in_order_by_hand(dir: &std::path::Path, server: &HyllaServer) {
    let work = server.work_graph().expect("work graph");
    let settings_path = Utf8PathBuf::from_path_buf(dir.join("settings.db")).expect("utf8");
    let settings = hylla_settings::SettingsDb::open(&settings_path)
        .await
        .expect("settings");
    settings
        .seed_default_board_delivery()
        .await
        .expect("delivery policy");
    hylla_work::board_columns(&settings).await.expect("columns");
    let board = Board::new(work, &settings);
    let by = Author::new(ORCH).expect("author");
    let at = work.high_water().await.expect("pin");
    let places = work.board_card_places_at(at).await.expect("places");
    for column in SPREAD_COLUMNS {
        let lowest = places
            .iter()
            .find(|place| !place.archived && place.column.as_deref() == Some(column))
            .expect("a card in the column");
        for position in [0, 1] {
            let card = work.node(&lowest.id).await.expect("card");
            let moved = board
                .place_outcome(&card, &by, column, Some(position))
                .await;
            if moved.expect("placed").changed {
                break;
            }
        }
        let saved = work.column_order(column).await.expect("order row");
        let listed = saved.and_then(|row| row.order).map_or(0, |list| list.len());
        assert!(
            listed > 100,
            "{column}: its saved order lists the column, {listed}"
        );
    }
}

/// The node id of card `key`.
fn card_id(server: &HyllaServer, key: &str) -> NodeId {
    let work = server.work_graph().expect("work graph");
    work.id_for(WorkNodeKind::Card, key).expect("id")
}

/// The id of `column`'s saved-order row.
async fn order_row(server: &HyllaServer, column: &str) -> NodeId {
    let work = server.work_graph().expect("work graph");
    let row = work.column_order(column).await.expect("order read");
    row.expect("the column was put in order").id
}

/// Whether `column`'s saved order lists card `key`.
async fn lists(server: &HyllaServer, column: &str, key: &str) -> bool {
    let work = server.work_graph().expect("work graph");
    let row = work.column_order(column).await.expect("order read");
    let list = row.and_then(|row| row.order).unwrap_or_default();
    list.contains(&card_id(server, key))
}

/// `read`'s answer and how many times it asked for row `id` by id.
async fn row_reads<T>(
    faulty: &Faulty,
    id: &NodeId,
    read: impl std::future::Future<Output = T>,
) -> (T, usize) {
    let tracked = || {
        faulty
            .tracked_node_reads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    *tracked() = Some((id.clone(), 0));
    let answer = read.await;
    let reads = tracked().take().map_or(0, |(_, reads)| reads);
    (answer, reads)
}

async fn create(server: &HyllaServer, key: &str, column: &str) {
    server
        .run_card_create(CardCreateParams {
            card_id: Some(key.into()),
            author: ORCH.into(),
            column: column.into(),
            title: format!("Title of {key}"),
            body: "body".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("card");
}

async fn place(server: &HyllaServer, key: &str, column: &str, position: Option<u32>) {
    let moved = server
        .run_card_move(CardMoveParams {
            card_key: key.into(),
            author: ORCH.into(),
            column: column.into(),
            position,
            ask: None,
        })
        .await
        .expect("move");
    assert!(moved.changed, "{key} moved to {column} at {position:?}");
}

async fn pin(server: &HyllaServer, key: &str) {
    server
        .run_card_pin(CardPinParams {
            card_key: key.into(),
            author: ORCH.into(),
            pinned: true,
        })
        .await
        .expect("pin");
}

async fn comment(server: &HyllaServer, key: &str) {
    server
        .run_card_comment(CardCommentParams {
            card_key: Some(key.into()),
            author: Some(ORCH.into()),
            body: "a note".into(),
            notify: Some(false),
            ..CardCommentParams::default()
        })
        .await
        .expect("comment");
}

async fn archive(server: &HyllaServer, key: &str) {
    server
        .run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: key.into(),
                author: ORCH.into(),
                archive_reach: None,
            },
        )
        .await
        .expect("archive");
}

/// Writes a new version of each stored row of `rows`, all in one write: with `Some`
/// content, holding it; with `None`, unchanged.
pub(super) async fn rewrite_rows(
    storage: &Arc<dyn hylla_storage::Storage>,
    rows: &[(NodeId, Option<&str>)],
) {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, SnapshotWindow};
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let mark = storage.high_water(&scope).await.expect("mark");
    let next = Snapshot::committed(mark.value() / Snapshot::SCALE + 1).expect("next");
    let mut nodes = Vec::with_capacity(rows.len());
    for (id, content) in rows {
        let mut row = storage.get_node(&scope, id).await.expect("row");
        if let Some(content) = *content {
            row.core.content = Some(content.into());
        }
        row.version = SnapshotWindow::open(next);
        nodes.push(row);
    }
    storage
        .apply(ChangeSet {
            scope,
            nodes,
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("rewrite rows");
}

/// A settings request on `key` that `settings.db` decided and the board has not answered
/// yet: the request's question id, then the id its answer will have.
pub(super) async fn decided_question(server: &HyllaServer, key: &str) -> (String, String) {
    decided_question_after(server, key, async {}).await
}

/// As [`decided_question`], with `between` run once the request is asked and before it
/// is decided.
async fn decided_question_after(
    server: &HyllaServer,
    key: &str,
    between: impl std::future::Future<Output = ()>,
) -> (String, String) {
    let settings = server.settings_db().expect("settings");
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.on", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let mut limits = Cascade::new();
    limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
    let limits = WorkLimits::resolve(&limits).expect("limits");
    let work = server.work_graph().expect("work graph");
    let card = work.id_for(WorkNodeKind::Card, key).expect("id");
    let question = work
        .ask_settings(
            &card,
            NewQuestion {
                key: format!("ask-{key}"),
                author: Author::new(ORCH).expect("author"),
                title: "Approve a settings change?".into(),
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
            &limits,
        )
        .await
        .expect("ask");
    between.await;
    settings
        .settings_request_decide(
            question.id.as_str(),
            hylla_settings::SettingsDecision::Approve,
            &changes,
        )
        .await
        .expect("record only");
    let answer = work
        .answer_id_of(&question.id)
        .await
        .expect("answer id")
        .to_string();
    (question.id.to_string(), answer)
}
