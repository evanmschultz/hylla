//! A board read gives each card's place in its column (`position`) only when it asks with
//! `include_position: true`. Counting a place reads every card in the column, so a read
//! that does not ask reads no column's order: a card read and a read of named cards then
//! cost the same on a board seven times larger. On both board-file formats. Card
//! core-agent-read-returns-sort-key-not-counted-place-2026-11-13.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::WorkGraph;

use super::board_get_scoped_tests::{LARGE, SMALL, cost, sized_board};
use super::saved_order_tests::put_in_order_by_hand;
use super::*;
use crate::ScopeBinding;
use crate::testing::Faulty;

pub(super) const ORCH: &str = "orch";

/// `include_position: true`.
pub(super) const ASKED: Option<bool> = Some(true);

/// A read of card `key`.
pub(super) fn card(key: &str, include_position: Option<bool>) -> CardGetParams {
    CardGetParams {
        card_id: key.to_owned(),
        include_position,
        ..CardGetParams::default()
    }
}

/// A read of the cards `keys` names.
pub(super) fn named(keys: &[String], include_position: Option<bool>) -> BoardGetParams {
    BoardGetParams {
        card_ids: Some(keys.to_vec()),
        include_position,
        ..BoardGetParams::default()
    }
}

/// A page of twenty cards.
pub(super) fn page(include_position: Option<bool>) -> BoardGetParams {
    BoardGetParams {
        limit: Some(20),
        include_position,
        ..BoardGetParams::default()
    }
}

/// Every card on the board.
pub(super) fn every(include_position: Option<bool>) -> BoardGetParams {
    BoardGetParams {
        include_position,
        ..BoardGetParams::default()
    }
}

/// A reply as the JSON an agent receives.
fn json<T: Serialize>(read: Result<T, CardToolError>) -> String {
    serde_json::to_string(&read.expect("read")).expect("json")
}

/// `read` as JSON with every card's place cleared.
fn unplaced(mut read: BoardOutput) -> String {
    for card in &mut read.cards {
        card.position = None;
    }
    serde_json::to_string(&read).expect("json")
}

/// The keys of the first page's twenty cards, read with no place.
async fn first_page_keys(server: &HyllaServer) -> Vec<String> {
    let keys: Vec<String> = server
        .run_board_get_scoped(page(None))
        .await
        .expect("page")
        .cards
        .into_iter()
        .map(|card| card.card_id)
        .collect();
    assert_eq!(keys.len(), 20, "control: a page of twenty cards");
    keys
}

/// A real store of `format` that counts its column order reads, served with the board's
/// declared columns: `first` and `second` in `backlog`, `other` in `ready`.
pub(super) struct Rig {
    _dir: tempfile::TempDir,
    pub(super) faulty: Arc<Faulty>,
    pub(super) server: HyllaServer,
}

impl Rig {
    pub(super) async fn new(format: BoardFormat) -> Self {
        let dir = tempfile::tempdir().expect("fixture");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        prepare_board_file(path.as_std_path(), format).expect("board file");
        let real = hylla_work::open_sqlite_at(&path, &cascade)
            .await
            .expect("the real work store");
        let faulty = Arc::new(Faulty::over(Arc::new(real)));
        let work = WorkGraph::from_storage(Arc::clone(&faulty) as Arc<dyn hylla_storage::Storage>)
            .await
            .expect("graph");
        assert_eq!(work.format(), format, "the board's format");
        let settings_path =
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let settings = hylla_settings::SettingsDb::open(&settings_path)
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        hylla_work::board_columns(&settings).await.expect("columns");
        let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("corpus");
        let mut limits = Cascade::new();
        limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_settings(settings)
            .with_work_limits(hylla_work::WorkLimits::resolve(&limits).expect("limits"))
            .with_work(work);
        for (key, column) in [
            ("first", "backlog"),
            ("second", "backlog"),
            ("other", "ready"),
        ] {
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
        Self {
            _dir: dir,
            faulty,
            server,
        }
    }

    /// `read`'s answer and the column order reads it made.
    async fn orders_read<T>(&self, read: impl std::future::Future<Output = T>) -> (T, usize) {
        self.faulty.order_reads.store(0, SeqCst);
        let answer = read.await;
        (answer, self.faulty.order_reads.load(SeqCst))
    }
}

/// A read that does not ask gives no card a place and reads no column's order, on every
/// route. Asking gives each card a place and reads the order: the control that the field
/// and the counter mean something. The whole-graph read holds every row already, so it
/// reads no column's order either way.
#[tokio::test]
async fn a_default_read_gives_no_place_and_reads_no_column_order_on_any_route() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        let keys = ["first".to_owned(), "other".to_owned()];
        for asked in [None, ASKED] {
            let counted = asked == ASKED;
            let (one, one_orders) = rig
                .orders_read(server.run_card_get(card("first", asked)))
                .await;
            let (by_name, named_orders) = rig
                .orders_read(server.run_board_get(named(&keys, asked)))
                .await;
            let (paged, page_orders) = rig
                .orders_read(server.run_board_get_scoped(page(asked)))
                .await;
            let (all, whole_orders) = rig
                .orders_read(server.run_board_get_whole(every(asked)))
                .await;
            let one = serde_json::to_value(one.expect("card read")).expect("json");
            assert_eq!(
                one.get("position").is_some(),
                counted,
                "{format} card read, asked {asked:?}: {one}"
            );
            for (route, reply, cards) in [
                ("named", by_name.expect("named read"), 2),
                ("page", paged.expect("page"), 3),
                ("whole", all.expect("whole read"), 3),
            ] {
                let reply = serde_json::to_value(reply).expect("json");
                let shown = reply["cards"].as_array().expect("cards");
                assert_eq!(shown.len(), cards, "{format} {route}: {reply}");
                for card in shown {
                    assert_eq!(
                        card.get("position").is_some(),
                        counted,
                        "{format} {route}, asked {asked:?}: {card}"
                    );
                }
            }
            assert_eq!(
                whole_orders, 0,
                "{format}: the whole-graph read reads no column's order"
            );
            for (route, orders) in [
                ("card read", one_orders),
                ("named", named_orders),
                ("page", page_orders),
            ] {
                if counted {
                    assert!(
                        orders > 0,
                        "{format} {route}: control, asking reads the order"
                    );
                } else {
                    assert_eq!(orders, 0, "{format} {route}: a default read read the order");
                }
            }
        }
    }
}

/// Asking for places changes nothing but `position`, and gives each card the place the
/// whole-graph read gives it: on every route, the reply that asked, with its places
/// cleared, is byte for byte the reply that did not. On both board-file formats.
#[tokio::test]
async fn asking_for_places_changes_nothing_but_position_on_any_route() {
    for format in BOARD_FORMATS {
        let (_dir, server) = sized_board(SMALL, format).await;
        let unasked_board = json(server.run_board_get_whole(every(None)).await);
        let board = server
            .run_board_get_whole(every(ASKED))
            .await
            .expect("whole read");
        let placed: HashMap<String, serde_json::Value> = board
            .cards
            .iter()
            .map(|card| {
                let value = serde_json::to_value(card).expect("json");
                (card.card_id.clone(), value)
            })
            .collect();
        assert!(
            placed.values().any(|card| card.get("position").is_some()),
            "{format}: control, the whole-graph read that asks gives places"
        );
        assert_eq!(
            unplaced(board),
            unasked_board,
            "{format}: the whole-graph read"
        );

        let paged = server
            .run_board_get_scoped(page(ASKED))
            .await
            .expect("page");
        assert_eq!(
            json(Ok(&paged)),
            json(server.run_board_get_whole(page(ASKED)).await),
            "{format}: a page that asks reads as the whole-graph read says"
        );
        let keys: Vec<String> = paged.cards.iter().map(|c| c.card_id.clone()).collect();
        assert_eq!(
            unplaced(paged),
            json(server.run_board_get_scoped(page(None)).await),
            "{format}: the page"
        );

        let by_name = server
            .run_board_get(named(&keys, ASKED))
            .await
            .expect("named read");
        assert_eq!(
            by_name.cards.len(),
            keys.len(),
            "{format}: every named card"
        );
        for card in &by_name.cards {
            assert_eq!(
                &serde_json::to_value(card).expect("json"),
                &placed[&card.card_id],
                "{format}: {} read by name as the whole-graph read says",
                card.card_id
            );
        }
        assert_eq!(
            unplaced(by_name),
            json(server.run_board_get(named(&keys, None)).await),
            "{format}: the named read"
        );

        let key = &keys[0];
        let mut one = server
            .run_card_get(card(key, ASKED))
            .await
            .expect("card read");
        let whole_place = placed[key].get("position").cloned();
        assert!(
            whole_place.is_some(),
            "{format}: control, {key} has a place"
        );
        assert_eq!(
            one.position.map(serde_json::Value::from),
            whole_place,
            "{format}: the card read gives the place the whole-graph read gives"
        );
        one.position = None;
        assert_eq!(
            json(Ok(&one)),
            json(server.run_card_get(card(key, None)).await),
            "{format}: the card read"
        );
    }
}

/// Payload rows and VM steps one read ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cost {
    rows: u64,
    steps: u64,
}

/// What each read cost on one board, the default form beside the form that asks.
#[derive(Debug)]
struct Reads {
    keys: Vec<String>,
    card: Cost,
    card_asked: Cost,
    named: Cost,
    named_asked: Cost,
    page: Cost,
    page_asked: Cost,
}

/// `read` run once, so a connection opening is not counted, then once measured.
async fn measured<T, Fut>(server: &HyllaServer, read: impl Fn() -> Fut) -> Cost
where
    Fut: std::future::Future<Output = Result<T, CardToolError>>,
{
    read().await.expect("warm");
    let (out, rows, steps) = cost(server, read()).await;
    out.expect("measured read");
    Cost { rows, steps }
}

async fn reads_on(cards: usize, format: BoardFormat) -> Reads {
    let (_dir, server) = sized_board(cards, format).await;
    let server = &server;
    let keys = first_page_keys(server).await;
    let (key, named_keys) = (&keys[0], &keys);
    let card_cost = measured(server, move || server.run_card_get(card(key, None))).await;
    let card_asked = measured(server, move || server.run_card_get(card(key, ASKED))).await;
    let named_cost = measured(server, move || {
        server.run_board_get(named(named_keys, None))
    })
    .await;
    let named_asked = measured(server, move || {
        server.run_board_get(named(named_keys, ASKED))
    })
    .await;
    let page_cost = measured(server, move || server.run_board_get_scoped(page(None))).await;
    let page_asked = measured(server, move || server.run_board_get_scoped(page(ASKED))).await;
    let reads = Reads {
        keys,
        card: card_cost,
        card_asked,
        named: named_cost,
        named_asked,
        page: page_cost,
        page_asked,
    };
    println!("{format} {cards} cards: {reads:?}");
    reads
}

/// The point of `include_position`: a default card read, and a default read of twenty
/// named cards, cost the same payload rows and the same VM steps on 500 cards and on
/// 3,500. The card read that asks is the control: its steps grow with its column. A
/// default page costs fewer steps than the page that asks, on both boards; what still
/// grows with the board is its read of where every card sits, which it needs to filter
/// and count the cards. That it reads no column's order at all is
/// `a_default_read_gives_no_place_and_reads_no_column_order_on_any_route`'s. On both
/// board-file formats.
#[tokio::test]
async fn a_default_card_read_and_named_read_cost_the_same_on_any_board_size() {
    let mut boards = Vec::new();
    for format in BOARD_FORMATS {
        let small = reads_on(SMALL, format).await;
        let large = reads_on(LARGE, format).await;
        boards.push((format, small, large));
    }
    for (format, small, large) in &boards {
        assert_eq!(
            small.keys, large.keys,
            "{format}: control, both boards' first page holds the same cards"
        );
        assert!(
            large.card_asked.steps > small.card_asked.steps,
            "{format}: control, a card read that asks reads its column, which grows: {} -> {}",
            small.card_asked.steps,
            large.card_asked.steps
        );
        assert_eq!(
            small.card, large.card,
            "{format}: a default card read on {SMALL} cards and on {LARGE}"
        );
        assert_eq!(
            small.named, large.named,
            "{format}: a default read of twenty named cards on {SMALL} cards and on {LARGE}"
        );
        for (cards, read) in [(SMALL, small), (LARGE, large)] {
            for (what, unasked, asked) in [
                ("card read", read.card, read.card_asked),
                ("named read", read.named, read.named_asked),
                ("page", read.page, read.page_asked),
            ] {
                assert!(
                    unasked.steps < asked.steps,
                    "{format}, {cards} cards, {what}: {} VM steps by default, {} asking",
                    unasked.steps,
                    asked.steps
                );
            }
        }
    }
}

/// `include_position: false` reads as leaving it out, and a misspelt flag is refused,
/// never read as leaving it out.
#[tokio::test]
async fn include_position_false_reads_as_omitted_and_an_unknown_field_is_refused() {
    let misspelt = serde_json::json!({"card_id": "first", "include_positions": true});
    let refused = serde_json::from_value::<CardGetParams>(misspelt);
    assert!(refused.is_err(), "{refused:?}");
    let misspelt = serde_json::json!({"include_positions": true});
    let refused = serde_json::from_value::<BoardGetParams>(misspelt);
    assert!(refused.is_err(), "{refused:?}");
    let off = serde_json::json!({"card_id": "first", "include_position": false});
    let off = serde_json::from_value::<CardGetParams>(off).expect("false is a value");
    assert_eq!(off.include_position, Some(false));
    let off = serde_json::json!({"include_position": false});
    let off = serde_json::from_value::<BoardGetParams>(off).expect("false is a value");
    assert_eq!(off.include_position, Some(false));
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        let keys = ["first".to_owned(), "other".to_owned()];
        assert_eq!(
            json(server.run_card_get(card("first", Some(false))).await),
            json(server.run_card_get(card("first", None)).await),
            "{format}: the card read"
        );
        assert_eq!(
            json(server.run_board_get(named(&keys, Some(false))).await),
            json(server.run_board_get(named(&keys, None)).await),
            "{format}: the named read"
        );
        assert_eq!(
            json(server.run_board_get_scoped(page(Some(false))).await),
            json(server.run_board_get_scoped(page(None)).await),
            "{format}: the page"
        );
        assert_eq!(
            json(server.run_board_get_whole(every(Some(false))).await),
            json(server.run_board_get_whole(every(None)).await),
            "{format}: the whole-graph read"
        );
    }
}

/// `read` run once to warm, then three times timed, one `SORTKEY` line a run.
async fn timed<T, Fut>(format: BoardFormat, what: &str, form: &str, read: impl Fn() -> Fut)
where
    Fut: std::future::Future<Output = Result<T, CardToolError>>,
{
    read().await.expect("warm");
    for run in 1..=3 {
        let started = std::time::Instant::now();
        read().await.expect("timed read");
        let ms = started.elapsed().as_secs_f64() * 1e3;
        println!("SORTKEY {format} {LARGE} cards, {what}, {form}: run {run}, {ms:.2} ms");
    }
}

/// Wall time of a default card read, a default read of twenty named cards and a default
/// page of twenty, each beside the form that asks for places, on 3,500 cards; then the
/// default reads again once each spread column is put in order by hand, so each saved
/// order row lists its column's ~875 cards. It asserts nothing: the ready call reads its
/// lines against the single-digit-millisecond bound.
#[tokio::test]
#[ignore = "a measurement run by hand: wall time of board reads with and without places on 3,500 cards; card core-agent-read-returns-sort-key-not-counted-place-2026-11-13"]
async fn a_read_with_and_without_places_is_timed() {
    for format in BOARD_FORMATS {
        let (dir, server) = sized_board(LARGE, format).await;
        let server = &server;
        let keys = first_page_keys(server).await;
        let (key, keys) = (&keys[0], &keys);
        for ordered in [false, true] {
            let forms = if ordered {
                put_in_order_by_hand(dir.path(), server).await;
                vec![("default, columns put in order by hand", None)]
            } else {
                vec![("default", None), ("include_position", ASKED)]
            };
            for (form, asked) in forms {
                timed(format, "card read", form, move || {
                    server.run_card_get(card(key, asked))
                })
                .await;
                timed(format, "named read of 20", form, move || {
                    server.run_board_get(named(keys, asked))
                })
                .await;
                timed(format, "page of 20", form, move || {
                    server.run_board_get(page(asked))
                })
                .await;
            }
        }
    }
}
