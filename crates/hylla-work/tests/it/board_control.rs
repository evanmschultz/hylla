//! Board control on the real stores: a real `work.db` and a real
//! `settings.db`, through the public surface every caller uses.
//!
//! "Your order" and pins, moves within and between columns, the thread line
//! every change writes and who it reaches, edits kept in history, declared
//! kinds and colours, entry labels and notify flags, and removing a column
//! only once it is empty.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{BoardAliases, BoardRecipients, SettingsDb, SettingsError};
use hylla_work::{
    Author, Board, BoardChange, BoardControlError, CardChange, ChangeLine, EntryMeta, NewCard,
    NewWorkNode, OrderWrite, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode,
    WorkNodeKind, board_columns,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct Stores {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
}

async fn stores() -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings
        .board_recipients_set(&BoardRecipients {
            default: vec!["orchestrator".to_owned()],
        })
        .await
        .expect("recipients");
    Stores {
        _dir: dir,
        work,
        settings,
    }
}

fn developer() -> Author {
    Author::new(hylla_work::DEVELOPER).expect("author")
}

fn agent() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn card(s: &Stores, key: &str, column: &str) -> WorkNode {
    card_by(s, key, column, agent()).await
}

async fn card_by(s: &Stores, key: &str, column: &str, author: Author) -> WorkNode {
    let columns = board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    s.work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author,
                title: format!("Card {key}"),
                column: column.to_owned(),
                body: format!("text of {key}"),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("card")
}

/// The column's order from the whole graph, held equal to the order its full
/// facts make and to the order its order read makes.
async fn order_of(s: &Stores, column: &str) -> Vec<NodeId> {
    let whole = Board::new(&s.work, &s.settings)
        .order()
        .await
        .expect("order")
        .columns
        .get(column)
        .cloned()
        .unwrap_or_default();
    let at = s.work.high_water().await.expect("pin");
    let columns = [column.to_owned()];
    let rows = s
        .work
        .column_orders_head_at(&columns, at)
        .await
        .expect("order rows");
    let facts = s
        .work
        .card_facts_in_columns_at(&columns, at)
        .await
        .expect("facts read");
    let orders = s
        .work
        .card_orders_in_columns_at(&columns, at)
        .await
        .expect("order read");
    for (read, order) in [
        ("facts", rows.board_order_from_facts(&facts)),
        ("order", rows.board_order_from_orders(&orders)),
    ] {
        let order = order
            .expect("order")
            .columns
            .get(column)
            .cloned()
            .unwrap_or_default();
        assert_eq!(order, whole, "{column}: the {read} read's order");
    }
    whole
}

/// Every board-change line on `card`, oldest first.
async fn lines(s: &Stores, card: &WorkNode) -> Vec<WorkNode> {
    let head = s.work.head().await.expect("head");
    head.sources_into(&card.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("entry"))
        .filter(|n| n.change.is_some())
        .collect()
}

async fn now(s: &Stores, card: &WorkNode) -> WorkNode {
    s.work.node(&card.id).await.expect("read")
}

#[tokio::test]
async fn retained_writer_checks_live_format_before_move_and_pin() {
    use hylla_storage::{StorageError, WORK_FORMAT_LEAN};

    let newer = WORK_FORMAT_LEAN + 1;
    for upgrade in [false, true] {
        let s = stores().await;
        let board = Board::new(&s.work, &s.settings);
        let moved = card(&s, "move-me", "backlog").await;
        let pinned = card(&s, "pin-me", "backlog").await;
        let before = s.work.high_water().await.expect("initial board head");
        if upgrade {
            // Another build advances the file after this writer has opened it.
            rusqlite::Connection::open(s._dir.path().join("work.db"))
                .expect("fixture connection")
                .pragma_update(None, "user_version", newer)
                .expect("stamp newer format");
        }

        let place = board.place(&moved, &developer(), "ready", None).await;
        let pin = board.pin(&pinned, &developer(), true).await;
        if upgrade {
            for error in [
                place.expect_err("move refused"),
                pin.expect_err("pin refused"),
            ] {
                assert!(
                    matches!(&error, BoardControlError::Work(work)
                    if matches!(work.as_ref(), WorkError::Storage(StorageError::SchemaTooNew { found, supported })
                        if *found == newer && *supported == WORK_FORMAT_LEAN)),
                    "{error}"
                );
            }
            assert_eq!(s.work.high_water().await.expect("board head"), before);
            assert_eq!(order_of(&s, "backlog").await, [pinned.id.clone(), moved.id]);
            assert!(order_of(&s, "ready").await.is_empty());
            assert!(!now(&s, &pinned).await.pinned);
        } else {
            place.expect("move on supported format");
            pin.expect("pin on supported format");
            assert_eq!(order_of(&s, "ready").await, [moved.id]);
            assert!(now(&s, &pinned).await.pinned);
        }
    }
}

/// New cards arrive on top; a card put in a place keeps it; a card that
/// arrives after the person ordered the column goes above the ordered ones; a
/// pinned card stays on top in every case.
#[tokio::test]
async fn your_order_keeps_the_persons_places_new_cards_on_top_and_pins_first() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    let c = card(&s, "c", "backlog").await;
    assert_eq!(
        order_of(&s, "backlog").await,
        [c.id.clone(), b.id.clone(), a.id.clone()],
        "newest first until the person orders the column"
    );

    board
        .place(&now(&s, &a).await, &developer(), "backlog", Some(0))
        .await
        .expect("put a on top");
    assert_eq!(
        order_of(&s, "backlog").await,
        [a.id.clone(), c.id.clone(), b.id.clone()]
    );

    let d = card(&s, "d", "backlog").await;
    assert_eq!(
        order_of(&s, "backlog").await,
        [d.id.clone(), a.id.clone(), c.id.clone(), b.id.clone()],
        "a card that arrives later goes on top of the ones the person placed"
    );

    board
        .pin(&now(&s, &b).await, &developer(), true)
        .await
        .expect("pin b");
    assert_eq!(
        order_of(&s, "backlog").await,
        [b.id.clone(), d.id.clone(), a.id.clone(), c.id.clone()],
        "a pinned card stays on top"
    );
    board
        .place(&now(&s, &d).await, &developer(), "backlog", Some(0))
        .await
        .expect("drag d to the very top");
    assert_eq!(
        order_of(&s, "backlog").await[0],
        b.id,
        "dragging above a pinned card still leaves the pin on top"
    );

    // An escalation after the person placed a card brings it back to the top
    // of the unpinned cards.
    s.work
        .escalate(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "esc".to_owned(),
                author: agent(),
                body: "look at c".to_owned(),
                to: Vec::new(),
            },
            c.id.clone(),
        )
        .await
        .expect("escalate");
    assert_eq!(
        order_of(&s, "backlog").await[..2],
        [b.id.clone(), c.id.clone()],
        "an escalation is an arrival"
    );

    // Unpinning drops the card back into the person's order.
    board
        .pin(&now(&s, &b).await, &developer(), false)
        .await
        .expect("unpin");
    assert!(!now(&s, &b).await.pinned);
}

/// One thread entry of `kind` on `on` by an agent, linked by `edge`.
async fn entry(s: &Stores, key: &str, kind: WorkNodeKind, edge: WorkEdgeKind, on: &NodeId) {
    s.work
        .create(
            NewWorkNode {
                kind,
                key: key.to_owned(),
                author: agent(),
                body: format!("{key} says"),
                to: Vec::new(),
            },
            &[(edge, on.clone())],
        )
        .await
        .expect("entry");
}

/// The order around a page's cards, which reads only what order needs of the rest
/// of their columns, is the whole graph's: with a pinned card, an archived one, a
/// card placed and then active, a question answered after the place, a column with
/// an order row and one with none.
#[tokio::test]
async fn the_order_around_a_page_is_the_whole_graphs_order() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    let c = card(&s, "c", "backlog").await;
    let d = card(&s, "d", "backlog").await;
    let e = card(&s, "e", "backlog").await;
    let r = card(&s, "r", "ready").await;
    let q = card(&s, "q", "ready").await;
    board
        .place(&now(&s, &a).await, &developer(), "backlog", Some(4))
        .await
        .expect("drag a to the bottom");
    board
        .pin(&now(&s, &c).await, &developer(), true)
        .await
        .expect("pin c");
    board
        .archive(&now(&s, &d).await, &developer(), true)
        .await
        .expect("archive d");
    let question = s.work.id_for(WorkNodeKind::Question, "on-b").expect("id");
    entry(&s, "on-b", WorkNodeKind::Question, WorkEdgeKind::On, &b.id).await;
    entry(&s, "on-a", WorkNodeKind::Comment, WorkEdgeKind::On, &a.id).await;
    board
        .place(&now(&s, &b).await, &developer(), "backlog", Some(3))
        .await
        .expect("drag b down again");
    entry(
        &s,
        "late",
        WorkNodeKind::Answer,
        WorkEdgeKind::Answers,
        &question,
    )
    .await;
    entry(&s, "on-r", WorkNodeKind::Comment, WorkEdgeKind::On, &r.id).await;

    let backlog = order_of(&s, "backlog").await;
    assert_eq!(
        backlog.len(),
        4,
        "the archived card has no place: {backlog:?}"
    );
    assert_eq!(
        backlog[..2],
        [c.id.clone(), b.id.clone()],
        "the pin, then the card answered after its place"
    );
    assert_eq!(order_of(&s, "ready").await, [r.id.clone(), q.id.clone()]);
    let whole = Board::new(&s.work, &s.settings)
        .order()
        .await
        .expect("whole order");
    let at = s.work.high_water().await.expect("pin");
    let page = s
        .work
        .card_facts_of_at(&[e.id.clone(), q.id.clone()], at)
        .await
        .expect("the page's cards");
    let around = s
        .work
        .board_order_around_at(
            &page,
            &hylla_work::settings_request::DecisionsAhead::default(),
            at,
        )
        .await
        .expect("the order around the page");
    for column in ["backlog", "ready"] {
        assert_eq!(
            around.columns.get(column),
            whole.columns.get(column),
            "{column}"
        );
    }
}

/// The board follows activity: a card the person dragged keeps its place
/// only until its next comment, question, answer, outcome or change, which
/// brings it back to the top; the cards around it keep theirs; pinned cards
/// sit above the rest, the latest activity first among them, whatever order
/// they were pinned in.
#[tokio::test]
async fn activity_brings_a_dragged_card_back_to_the_top_and_orders_the_pins() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    let c = card(&s, "c", "backlog").await;
    board
        .place(&now(&s, &c).await, &developer(), "backlog", Some(2))
        .await
        .expect("drag c to the bottom");
    assert_eq!(
        order_of(&s, "backlog").await,
        [b.id.clone(), a.id.clone(), c.id.clone()],
        "the drag holds"
    );

    // Each kind of activity on the dragged card brings it back on top, and
    // the person's other places stay as they were.
    let question = s.work.id_for(WorkNodeKind::Question, "q").expect("id");
    let steps: [(&str, WorkNodeKind, WorkEdgeKind, &NodeId); 4] = [
        ("comment", WorkNodeKind::Comment, WorkEdgeKind::On, &c.id),
        ("q", WorkNodeKind::Question, WorkEdgeKind::On, &c.id),
        (
            "answer",
            WorkNodeKind::Answer,
            WorkEdgeKind::Answers,
            &question,
        ),
        ("outcome", WorkNodeKind::Outcome, WorkEdgeKind::On, &c.id),
    ];
    for (key, kind, edge, on) in steps {
        board
            .place(&now(&s, &c).await, &developer(), "backlog", Some(2))
            .await
            .expect("drag c down again");
        assert_eq!(order_of(&s, "backlog").await[2], c.id, "{key}: placed");
        entry(&s, key, kind, edge, on).await;
        assert_eq!(
            order_of(&s, "backlog").await,
            [c.id.clone(), b.id.clone(), a.id.clone()],
            "{key} brings the dragged card back on top"
        );
    }
    board
        .place(&now(&s, &c).await, &developer(), "backlog", Some(2))
        .await
        .expect("drag c down once more");
    board
        .edit(
            &now(&s, &c).await,
            &agent(),
            Some("Card c, renamed".to_owned()),
            None,
            &WorkLimits::resolve(&cascade()).expect("limits"),
        )
        .await
        .expect("edit");
    assert_eq!(
        order_of(&s, "backlog").await[0],
        c.id,
        "an edit is activity too"
    );

    // Pinned in the order a then b; b's latest activity puts it first, and a
    // comment on a puts a first again.
    board
        .pin(&now(&s, &a).await, &developer(), true)
        .await
        .expect("pin a");
    board
        .pin(&now(&s, &b).await, &developer(), true)
        .await
        .expect("pin b");
    assert_eq!(
        order_of(&s, "backlog").await,
        [b.id.clone(), a.id.clone(), c.id.clone()],
        "the latest pin first"
    );
    entry(&s, "on-a", WorkNodeKind::Comment, WorkEdgeKind::On, &a.id).await;
    assert_eq!(
        order_of(&s, "backlog").await,
        [a.id.clone(), b.id.clone(), c.id.clone()],
        "among pins, the latest activity first"
    );
    // A drag cannot put a pinned card anywhere but the top.
    board
        .place(&now(&s, &b).await, &developer(), "backlog", Some(2))
        .await
        .expect("drag a pinned card down");
    assert_eq!(
        order_of(&s, "backlog").await[..2],
        [b.id.clone(), a.id.clone()],
        "a pinned card stays among the pins, its drag its latest activity"
    );
}

/// A move to another column at a place lands there and leaves its old
/// column's order; a move with no place arrives on top. Each writes one line
/// in the card's thread naming who and when, and the person's moves are sent
/// to the declared recipients while an agent's reach no one.
#[tokio::test]
async fn a_move_lands_where_asked_and_writes_a_line_that_reaches_the_orchestrator() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    let r1 = card(&s, "r1", "ready").await;
    let r2 = card(&s, "r2", "ready").await;
    board
        .place(&now(&s, &b).await, &developer(), "backlog", Some(1))
        .await
        .expect("order backlog");

    let moved = board
        .place(&now(&s, &b).await, &developer(), "ready", Some(1))
        .await
        .expect("move b to ready, second place");
    assert_eq!(moved.column.as_deref(), Some("ready"));
    assert_eq!(
        order_of(&s, "ready").await,
        [r2.id.clone(), b.id.clone(), r1.id.clone()]
    );
    let backlog_list = s
        .work
        .column_order("backlog")
        .await
        .expect("read")
        .expect("ordered")
        .order
        .expect("list");
    assert!(
        !backlog_list.contains(&b.id),
        "the card left the order of the column it left"
    );

    let by_agent = board
        .place(&now(&s, &a).await, &agent(), "ready", None)
        .await
        .expect("agent moves a");
    assert_eq!(by_agent.author.as_str(), "orchestrator");
    assert_eq!(
        order_of(&s, "ready").await[0],
        a.id,
        "with no place, the card arrives on top"
    );

    let mine = lines(&s, &b).await;
    let last = mine.last().expect("a line");
    assert_eq!(last.author.as_str(), hylla_work::DEVELOPER);
    assert_eq!(last.body, "Moved from Backlog to Ready. Put at place 2.");
    assert_eq!(
        last.to,
        ["orchestrator"],
        "the person's move reaches the orchestrator"
    );
    assert_eq!(last.notify, Some(true));
    assert!(last.sent_at.is_some(), "when");
    assert_eq!(
        last.change,
        Some(BoardChange::Moved {
            from: "backlog".to_owned(),
            to: "ready".to_owned(),
            position: Some(1),
            revealed: false,
            concealed: false,
        })
    );
    let theirs = lines(&s, &a).await;
    assert_eq!(theirs.len(), 1);
    assert!(
        theirs[0].to.is_empty(),
        "an agent's move is recorded, sent to no one"
    );
    assert_eq!(theirs[0].notify, Some(false));

    // A card put back where it already is writes nothing.
    let before = s.work.high_water().await.expect("mark");
    board
        .place(&now(&s, &b).await, &developer(), "ready", Some(2))
        .await
        .expect("same place");
    assert_eq!(s.work.high_water().await.expect("mark"), before);
}

#[derive(Clone, Copy)]
enum PlacementCase {
    CrossColumn,
    Reorder,
    Noop,
}

async fn placement_authors(prior: &str, mover: &str, case: PlacementCase) {
    let mut s = stores().await;
    s.work = s.work.with_author_ids(s.settings.clone());
    let board = Board::new(&s.work, &s.settings);
    let prior = Author::new(prior).expect("prior author");
    let mover = Author::new(mover).expect("mover");
    let a = card_by(&s, "authored", "backlog", prior.clone()).await;
    let b = card(&s, "beside", "backlog").await;
    let ready = card(&s, "destination", "ready").await;
    let prior = s.work.identified(prior).await.expect("prior identity");
    let mover = s.work.identified(mover).await.expect("mover identity");
    assert_eq!(a.author, prior);
    uuid::Uuid::parse_str(prior.id().expect("prior identity UUID")).expect("valid prior UUID");
    uuid::Uuid::parse_str(mover.id().expect("mover identity UUID")).expect("valid mover UUID");
    assert_ne!(prior.id(), mover.id());

    // An existing order makes a reorder prove replacement, not just creation.
    board
        .place(&b, &prior, "backlog", Some(1))
        .await
        .expect("establish prior author's order");
    assert_eq!(order_of(&s, "backlog").await, [a.id.clone(), b.id.clone()]);
    let before = now(&s, &a).await;
    let history_before = board.history(&a.id).await.expect("history before");
    let order_before = s.work.column_order("backlog").await.expect("order before");
    let shown_before = board.order().await.expect("shown order before");
    let head = s.work.head().await.expect("head before");
    let thread_before = head.sources_into(&a.id, WorkEdgeKind::On);
    let lines_before = lines(&s, &a).await;
    let mark_before = s.work.high_water().await.expect("mark before");
    let (column, position) = match case {
        PlacementCase::CrossColumn => ("ready", Some(1)),
        PlacementCase::Reorder => ("backlog", Some(1)),
        PlacementCase::Noop => ("backlog", Some(0)),
    };
    let outcome = board
        .place_outcome(&before, &mover, column, position)
        .await
        .expect("place as distinct mover");
    let after = now(&s, &a).await;
    assert_eq!(
        outcome.card, after,
        "returned version is the stored version"
    );
    assert_eq!(outcome.actor, mover);
    assert_eq!(outcome.changed, !matches!(case, PlacementCase::Noop));
    let history_after = board.history(&a.id).await.expect("history after");
    let order_after = s.work.column_order("backlog").await.expect("order after");
    let said = lines(&s, &a).await;
    match case {
        PlacementCase::CrossColumn => {
            assert_eq!(after.id, before.id);
            assert_ne!(after.uuid, before.uuid);
            assert_eq!(after.author, mover);
            assert_eq!(after.column.as_deref(), Some("ready"));
            assert_eq!(history_after.len(), history_before.len() + 1);
            assert!(
                history_after
                    .iter()
                    .any(|v| v.node.uuid == before.uuid && v.node.author == prior)
            );
            assert!(
                history_after
                    .iter()
                    .any(|v| v.node == after && v.window.snapshot_end.is_none())
            );
            assert_eq!(order_of(&s, "backlog").await, std::slice::from_ref(&b.id));
            assert_eq!(
                order_of(&s, "ready").await,
                [ready.id.clone(), a.id.clone()]
            );
            assert_eq!(said.len(), lines_before.len() + 1);
            let line = said.last().expect("move line");
            assert_eq!(line.author, mover);
            assert_eq!(
                line.change,
                Some(BoardChange::Moved {
                    from: "backlog".to_owned(),
                    to: "ready".to_owned(),
                    position: Some(1),
                    revealed: false,
                    concealed: false,
                })
            );
            let destination = s
                .work
                .column_order("ready")
                .await
                .expect("destination order")
                .expect("stored");
            assert_eq!(destination.author, mover);
        }
        PlacementCase::Reorder => {
            // A placement changes the order and its line, not the card version.
            assert_eq!(after, before);
            assert_eq!(after.author, prior);
            assert_eq!(history_after, history_before);
            assert_eq!(order_of(&s, "backlog").await, [b.id.clone(), a.id.clone()]);
            assert_eq!(said.len(), lines_before.len() + 1);
            let line = said.last().expect("reorder line");
            assert_eq!(line.author, mover);
            assert_eq!(
                line.change,
                Some(BoardChange::Reordered {
                    column: "backlog".to_owned(),
                    position: 1,
                })
            );
        }
        PlacementCase::Noop => {
            assert_eq!(after, before);
            assert_eq!(after.author, prior);
            assert_eq!(s.work.high_water().await.expect("mark after"), mark_before);
            assert_eq!(history_after, history_before);
            assert_eq!(order_after, order_before);
            assert_eq!(
                board.order().await.expect("shown order after").columns,
                shown_before.columns
            );
            assert_eq!(said, lines_before);
            assert_eq!(
                s.work
                    .head()
                    .await
                    .expect("head after")
                    .sources_into(&a.id, WorkEdgeKind::On),
                thread_before
            );
        }
    }
    if !matches!(case, PlacementCase::Noop) {
        let old = order_before.expect("prior order");
        let new = order_after.expect("changed order");
        assert_ne!(new.uuid, old.uuid);
        assert_ne!(new.order, old.order);
        assert_eq!(new.author, mover);
        assert!(s.work.high_water().await.expect("mark after") > mark_before);
    }

    let root = Utf8PathBuf::from_path_buf(s._dir.path().to_path_buf()).expect("utf8");
    let reopened = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("independent work adapter");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("independent settings adapter");
    let persisted = Board::new(&reopened, &settings);
    assert_eq!(reopened.node(&a.id).await.expect("persisted card"), after);
    assert_eq!(
        persisted.history(&a.id).await.expect("persisted history"),
        history_after
    );
    assert_eq!(
        persisted.order().await.expect("persisted order").columns,
        board.order().await.expect("writer order").columns
    );
    assert_eq!(
        reopened.high_water().await.expect("persisted mark"),
        s.work.high_water().await.expect("writer mark")
    );
    for column in ["backlog", "ready"] {
        assert_eq!(
            reopened
                .column_order(column)
                .await
                .expect("persisted order node"),
            s.work
                .column_order(column)
                .await
                .expect("writer order node")
        );
    }
    let reader_head = reopened.head().await.expect("reader head");
    let writer_head = s.work.head().await.expect("writer head");
    let thread = writer_head.sources_into(&a.id, WorkEdgeKind::On);
    assert_eq!(reader_head.sources_into(&a.id, WorkEdgeKind::On), thread);
    for id in thread {
        assert_eq!(
            reader_head.node(&id).expect("persisted entry"),
            writer_head.node(&id).expect("writer entry")
        );
    }
}

#[tokio::test]
async fn cross_column_builder_prior_orchestrator_mover() {
    placement_authors("builder", "orchestrator", PlacementCase::CrossColumn).await;
}

#[tokio::test]
async fn cross_column_orchestrator_prior_builder_mover() {
    placement_authors("orchestrator", "builder", PlacementCase::CrossColumn).await;
}

#[tokio::test]
async fn reorder_builder_prior_orchestrator_mover() {
    placement_authors("builder", "orchestrator", PlacementCase::Reorder).await;
}

#[tokio::test]
async fn reorder_orchestrator_prior_builder_mover() {
    placement_authors("orchestrator", "builder", PlacementCase::Reorder).await;
}

#[tokio::test]
async fn noop_builder_prior_orchestrator_mover() {
    placement_authors("builder", "orchestrator", PlacementCase::Noop).await;
}

#[tokio::test]
async fn noop_orchestrator_prior_builder_mover() {
    placement_authors("orchestrator", "builder", PlacementCase::Noop).await;
}

async fn stale_placement_noop(case: &str) {
    let s = stores().await;
    let path = Utf8PathBuf::from_path_buf(s._dir.path().join("work.db")).expect("utf8");
    let second = WorkGraph::open_at(&path, &cascade()).await.expect("second");
    let board = Board::new(&s.work, &s.settings);
    let other = Board::new(&second, &s.settings);
    let made = card(&s, "stale-noop", "backlog").await;
    let stale = if case == "archived" {
        board.archive(&made, &agent(), true).await.expect("archive")
    } else {
        made
    };
    let current = match case {
        "no-position" => other
            .place(&stale, &developer(), "ready", None)
            .await
            .expect("other move"),
        "archived" => other
            .archive(&stale, &developer(), false)
            .await
            .expect("other restore"),
        "same-position" => other
            .pin(&stale, &developer(), true)
            .await
            .expect("other pin"),
        _ => unreachable!("test case"),
    };
    let before = s.work.high_water().await.expect("mark before");
    let history = board.history(&stale.id).await.expect("history before");
    let orders = board.order().await.expect("orders before").columns;
    let thread = lines(&s, &stale).await;
    let position = (case != "no-position").then_some(0);
    let result = board
        .place_outcome(&stale, &agent(), "backlog", position)
        .await;
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
    assert_eq!(now(&s, &stale).await, current);
    assert_eq!(
        board.history(&stale.id).await.expect("history after"),
        history
    );
    assert_eq!(board.order().await.expect("orders after").columns, orders);
    assert_eq!(lines(&s, &stale).await, thread);
    assert!(
        matches!(&result, Err(BoardControlError::Work(e)) if matches!(**e, WorkError::Drift { .. })),
        "a stale apparent no-op must report drift: {result:?}"
    );
}

#[tokio::test]
async fn stale_placement_noop_without_position_is_drift() {
    stale_placement_noop("no-position").await;
}

#[tokio::test]
async fn stale_placement_noop_archived_is_drift() {
    stale_placement_noop("archived").await;
}

#[tokio::test]
async fn stale_placement_noop_same_position_is_drift() {
    stale_placement_noop("same-position").await;
}

#[tokio::test]
async fn archived_placement_noop_keeps_actor_and_writes_nothing() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let made = card(&s, "archived-noop", "backlog").await;
    let archived = board.archive(&made, &agent(), true).await.expect("archive");
    let before = s.work.high_water().await.expect("mark before");
    let outcome = board
        .place_outcome(&archived, &developer(), "backlog", Some(0))
        .await
        .expect("no-op");
    assert_eq!(outcome.card, archived);
    assert_eq!(outcome.actor, developer());
    assert!(!outcome.changed);
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
}

/// Drafts are the person's: moving into Drafts sends one line, moving among
/// private cards sends nothing, and moving out reveals the card to the people
/// it names and no one else: no board default rides along.
#[tokio::test]
async fn drafts_send_one_line_in_nothing_inside_and_the_card_on_the_way_out() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    board
        .place(&now(&s, &a).await, &developer(), "drafts", None)
        .await
        .expect("into drafts");
    board
        .pin(&now(&s, &a).await, &developer(), true)
        .await
        .expect("pin in drafts");
    board
        .set_recipients(&now(&s, &a).await, &developer(), vec!["planner".to_owned()])
        .await
        .expect("pick who gets it, inside drafts");
    board
        .place(&now(&s, &a).await, &developer(), "ready", None)
        .await
        .expect("out of drafts");
    let seen = lines(&s, &a).await;
    assert_eq!(seen.len(), 4);
    assert!(
        seen[2].to.is_empty(),
        "a recipients change inside Drafts reaches no one"
    );
    assert!(matches!(
        seen[0].change,
        Some(BoardChange::Moved {
            concealed: true,
            revealed: false,
            ..
        })
    ));
    assert_eq!(seen[0].to, ["orchestrator"], "moving in sends one line");
    assert!(
        seen[1].to.is_empty(),
        "a change inside Drafts reaches no one"
    );
    assert!(matches!(
        seen[3].change,
        Some(BoardChange::Moved {
            revealed: true,
            concealed: false,
            ..
        })
    ));
    assert_eq!(
        seen[3].to,
        ["planner"],
        "sent to whom the card names, never the board's default"
    );
    assert_eq!(now(&s, &a).await.to, ["planner"]);
}

/// A draft that names no one stays a draft: the move out is refused naming
/// why, writes nothing, and the same card leaves once someone is picked. A
/// move among the person's own columns still needs no one.
#[tokio::test]
async fn a_draft_that_names_no_one_cannot_leave_drafts() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card_by(&s, "lonely", "drafts", developer()).await;
    assert!(a.to.is_empty());
    let before = s.work.high_water().await.expect("mark before");
    let refused = board
        .place(&now(&s, &a).await, &developer(), "ready", None)
        .await
        .expect_err("a draft for no one stays a draft");
    assert!(
        matches!(&refused, BoardControlError::NoRecipients { title, column }
            if title == "Card lonely" && column == "Drafts"),
        "{refused:?}"
    );
    let words = refused.to_string();
    assert!(
        words.contains("“Card lonely” goes to no one yet, so it stays in Drafts")
            && words.contains("Pick who gets it")
            && words.contains("Nothing was sent"),
        "{words}"
    );
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
    assert_eq!(now(&s, &a).await.column.as_deref(), Some("drafts"));
    board
        .set_recipients(&now(&s, &a).await, &developer(), vec!["planner".to_owned()])
        .await
        .expect("pick someone");
    let sent = board
        .place(&now(&s, &a).await, &developer(), "ready", None)
        .await
        .expect("now it goes");
    assert_eq!(sent.column.as_deref(), Some("ready"));
    assert_eq!(
        lines(&s, &a).await.last().map(|l| l.to.clone()),
        Some(vec!["planner".to_owned()])
    );
}

/// A draft an agent moves out, as the command line lets one, still goes
/// only to whom it names: the card itself reaches them, and the agent's
/// line reaches no one.
#[tokio::test]
async fn an_agent_sending_a_draft_adds_no_line_for_anyone() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card_by(&s, "picked", "drafts", developer()).await;
    board
        .set_recipients(&now(&s, &a).await, &developer(), vec!["planner".to_owned()])
        .await
        .expect("pick someone");
    board
        .place(&now(&s, &a).await, &agent(), "ready", None)
        .await
        .expect("sent");
    let last = lines(&s, &a).await.pop().expect("the move's line");
    assert!(
        matches!(last.change, Some(BoardChange::Moved { revealed: true, .. })),
        "{last:?}"
    );
    assert!(last.to.is_empty(), "{:?}", last.to);
    assert_eq!(now(&s, &a).await.to, ["planner"]);
}

/// Archive and Restore, and an edit of title and text: each a new version
/// whose earlier text stays in the card's history, each with its line.
#[tokio::test]
async fn archive_restore_and_edit_are_versioned_lines() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let a = card(&s, "a", "ready").await;
    let archived = board
        .archive(&now(&s, &a).await, &developer(), true)
        .await
        .expect("archive");
    assert!(archived.archived);
    let order = board.order().await.expect("order");
    assert_eq!(order.archived, std::slice::from_ref(&a.id));
    assert!(
        order
            .columns
            .get("ready")
            .is_none_or(|c| !c.contains(&a.id))
    );
    let restored = board
        .archive(&now(&s, &a).await, &developer(), false)
        .await
        .expect("restore");
    assert!(!restored.archived);
    assert_eq!(
        lines(&s, &a)
            .await
            .last()
            .map(|l| l.body.clone())
            .as_deref(),
        Some("Restored to Ready.")
    );

    let edited = board
        .edit(
            &now(&s, &a).await,
            &agent(),
            Some("A sharper title".to_owned()),
            Some("New text".to_owned()),
            &limits,
        )
        .await
        .expect("edit");
    assert_eq!(edited.title.as_deref(), Some("A sharper title"));
    assert_eq!(edited.body, "New text");
    let history = board.history(&a.id).await.expect("history");
    assert!(
        history
            .iter()
            .any(|v| v.node.title.as_deref() == Some("Card a") && v.node.body == "text of a"),
        "the earlier title and text stay in history"
    );
    assert_eq!(
        lines(&s, &a)
            .await
            .last()
            .map(|l| l.body.clone())
            .as_deref(),
        Some("Renamed from “Card a” to “A sharper title” and edited the text.")
    );
    let refused = board
        .edit(
            &now(&s, &a).await,
            &agent(),
            Some(String::new()),
            None,
            &limits,
        )
        .await
        .expect_err("blank title");
    assert!(
        matches!(&refused, BoardControlError::Work(e) if matches!(**e, WorkError::EmptyTitle)),
        "{refused:?}"
    );
    let unchanged = s.work.high_water().await.expect("mark");
    board
        .edit(
            &now(&s, &a).await,
            &agent(),
            Some("A sharper title".to_owned()),
            None,
            &limits,
        )
        .await
        .expect("same title");
    assert_eq!(s.work.high_water().await.expect("mark"), unchanged);
}

async fn living_writer(
    db: &SettingsDb,
    id: &str,
    name: &str,
    kind: &str,
) -> hylla_settings::ShortId {
    let short_id = hylla_settings::ShortId::parse(id).expect("short id");
    let declared = db
        .agent_type_get_by_name(kind)
        .await
        .expect("read")
        .expect("shipped type");
    db.agent_record_save(&hylla_settings::NewAgentRecord {
        short_id: short_id.clone(),
        name: name.into(),
        type_id: declared.id,
        terminal: None,
        start_folder: format!("/agents/{id}").into(),
        hylla_made_start_folder: false,
        working_folder: None,
        started_at: time::OffsetDateTime::UNIX_EPOCH,
        host: None,
    })
    .await
    .expect("save");
    db.agent_record_mark_living(&short_id)
        .await
        .expect("living");
    short_id
}

#[tokio::test]
async fn project_owned_adoption_is_once_only_and_requires_a_live_orch_or_the_person() {
    let s = stores().await;
    s.settings.seed_default_agent_types().await.expect("types");
    living_writer(&s.settings, "aaaaaa", "napier", "orch").await;
    living_writer(&s.settings, "bbbbbb", "scribe", "builder").await;
    s.settings
        .setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases":{"developer":"person"}}),
        )
        .await
        .expect("rename");
    let orch = Author::new("napier").unwrap();
    let builder = Author::new("scribe").unwrap();
    let person = Author::new("person").unwrap();
    let held = hylla_settings::claim_board_name(s._dir.path(), "scribe").unwrap();
    let claim = hylla_settings::claim_board_name(s._dir.path(), "napier").unwrap();
    let plain = Board::new(&s.work, &s.settings);
    let live = Board::new(&s.work, &s.settings).with_claim(&claim);
    let other = Board::new(&s.work, &s.settings).with_claim(&held);
    for maker in [developer(), person.clone(), Author::new("system").unwrap()] {
        let made = card_by(&s, maker.as_str(), "ready", maker.clone()).await;
        for (board, by) in [(&plain, &person), (&live, &orch)] {
            board
                .make_project_owned(&made, by)
                .await
                .expect_err("not an agent card");
        }
        assert_eq!(now(&s, &made).await, made);
    }
    for (board, by) in [
        (&plain, developer()),
        (&plain, person),
        (&live, orch.clone()),
    ] {
        let made = card_by(&s, &format!("by-{}", by.as_str()), "ready", builder.clone()).await;
        for (caller, denied) in [
            (&plain, &orch),
            (&other, &orch),
            (&other, &builder),
            (&plain, &agent()),
        ] {
            caller
                .make_project_owned(&made, denied)
                .await
                .expect_err("no authority");
        }
        let named = plain
            .set_editors(&made, &builder, vec!["reader".into()])
            .await
            .unwrap();
        assert!(
            matches!(board.make_project_owned(&made, &by).await, Err(BoardControlError::Work(error)) if matches!(*error, WorkError::Drift { .. }))
        );
        let adopted = board.make_project_owned(&named, &by).await.expect("adopt");
        assert!(adopted.project_owned && adopted.editors.is_empty());
        board
            .set_recipients(&adopted, &by, vec!["system".into()])
            .await
            .expect_err("system has no inbox");
        assert!(s.work.maker(&made.id).await.unwrap().is_system());
        board
            .make_project_owned(&adopted, &by)
            .await
            .expect_err("already adopted");
        let history = lines(&s, &made).await;
        assert_eq!(history.len(), 2);
        assert!(history.iter().any(|line| line.author == by
            && line.body == "Made this card the project's. Its maker is now system."
            && line.change
                == Some(BoardChange::Editors {
                    added: vec![],
                    removed: vec!["reader".into()]
                })));
    }
}

#[tokio::test]
async fn project_owned_survives_revisions_and_reopen_without_rewriting_the_past() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).unwrap();
    let parent = card(&s, "parent", "ready").await;
    let made = card(&s, "terms", "ready").await;
    assert!(!made.project_owned);
    let linked = board
        .edit_with_links(
            &made,
            &agent(),
            None,
            Some("[Parent](./ref/p)".into()),
            Some(hylla_work::ItemLinks {
                links: vec![hylla_work::NewLink {
                    key: "p".into(),
                    target: hylla_work::NewLinkTarget::Card(parent.id.clone()),
                }],
                ..Default::default()
            }),
            &limits,
        )
        .await
        .unwrap();
    let before = s.work.history(&made.id).await.unwrap();
    let adopted = board
        .make_project_owned(&linked, &developer())
        .await
        .unwrap();
    assert_eq!(
        (&adopted.title, &adopted.body, &adopted.links),
        (&linked.title, &linked.body, &linked.links)
    );
    board
        .edit(&adopted, &agent(), None, Some("No".into()), &limits)
        .await
        .expect_err("old maker");
    let moved = board
        .place(&adopted, &agent(), "backlog", None)
        .await
        .unwrap();
    let nested = board
        .reparent(&moved, &agent(), Some(&parent.id))
        .await
        .unwrap();
    let edited = board
        .edit(
            &nested,
            &developer(),
            Some("Glossary".into()),
            None,
            &limits,
        )
        .await
        .unwrap();
    let archived = board.archive(&edited, &agent(), true).await.unwrap();
    let root = Utf8PathBuf::from_path_buf(s._dir.path().to_owned()).unwrap();
    drop(s.work);
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .unwrap();
    assert_eq!(work.node(&made.id).await.unwrap(), archived);
    assert!(work.maker(&made.id).await.unwrap().is_system());
    let history = work.history(&made.id).await.unwrap();
    for (old, kept) in before.iter().zip(&history) {
        assert_eq!(old.node, kept.node);
    }
    assert_eq!(history.len(), before.len() + 5);
    assert!(history[before.len()..].iter().all(|v| v.node.project_owned));
    assert_eq!(history[before.len()].node.author, developer());
    assert_eq!(history.last().unwrap().node.author, agent());
}

async fn system_card(s: &Stores, key: &str, adopted: bool) -> WorkNode {
    if adopted {
        let made = card(s, key, "ready").await;
        Board::new(&s.work, &s.settings)
            .make_project_owned(&made, &developer())
            .await
            .unwrap()
    } else {
        card_by(s, key, "ready", Author::new("system").unwrap()).await
    }
}

#[tokio::test]
async fn system_card_patch_accepts_the_developer_before_and_after_a_rename() {
    for adopted in [false, true] {
        check_system_card_patch_accepts_the_developer_before_and_after_a_rename(adopted).await;
    }
}

async fn check_system_card_patch_accepts_the_developer_before_and_after_a_rename(adopted: bool) {
    let s = stores().await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let board = Board::new(&s.work, &s.settings);
    let made = system_card(&s, "glossary", adopted).await;
    let patch = |body: &str| hylla_work::CardPatch {
        body: Some(body.into()),
        ..Default::default()
    };
    let edited = board
        .patch(&made, &developer(), patch("First"), &limits)
        .await
        .expect("developer patch");
    assert_eq!(edited.body, "First");
    s.settings
        .setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"developer": "person"}}),
        )
        .await
        .expect("rename");
    let person = Author::new("person").expect("current name");
    let patched = board
        .patch(&edited, &person, patch("Second"), &limits)
        .await
        .expect("current developer patch");
    assert_eq!(patched.body, "Second");
    board
        .set_editors(&patched, &person, Vec::new())
        .await
        .expect("current developer can clear");
}

#[tokio::test]
async fn system_card_text_and_links_need_the_developer_or_a_live_orch_claim() {
    for adopted in [false, true] {
        check_system_card_text_and_links_need_the_developer_or_a_live_orch_claim(adopted).await;
    }
}

async fn check_system_card_text_and_links_need_the_developer_or_a_live_orch_claim(adopted: bool) {
    let s = stores().await;
    s.settings.seed_default_agent_types().await.expect("types");
    living_writer(&s.settings, "aaaaaa", "napier", "orch").await;
    living_writer(&s.settings, "bbbbbb", "scribe", "builder").await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let made = system_card(&s, "project", adopted).await;
    let other = card(&s, "agent", "ready").await;
    let board = Board::new(&s.work, &s.settings);
    let edited = board
        .edit(&made, &developer(), Some("Glossary".into()), None, &limits)
        .await
        .expect("developer edits system title");
    assert_eq!(edited.title.as_deref(), Some("Glossary"));
    let orch = Author::new("napier").expect("author");
    let builder = Author::new("scribe").expect("author");
    let held = hylla_settings::claim_board_name(s._dir.path(), "scribe").expect("builder claim");
    let builder_board = Board::new(&s.work, &s.settings).with_claim(&held);
    for (caller, by) in [(&board, &orch), (&builder_board, &builder)] {
        let err = caller
            .edit(&edited, by, None, Some("No".into()), &limits)
            .await
            .expect_err("not a live orch");
        assert_eq!(
            err.to_string(),
            "Only the developer or an orch writing under its live name claim can change a system card's title, text or links. Add a comment instead. Nothing was changed"
        );
    }
    let claim = hylla_settings::claim_board_name(s._dir.path(), "napier").expect("orch claim");
    let linked = board
        .with_claim(&claim)
        .edit_with_links(
            &edited,
            &orch,
            None,
            Some("See [other](./ref/a)".into()),
            Some(hylla_work::ItemLinks {
                links: vec![hylla_work::NewLink {
                    key: "a".into(),
                    target: hylla_work::NewLinkTarget::Card(other.id),
                }],
                ..Default::default()
            }),
            &limits,
        )
        .await
        .expect("live orch edits system text and links");
    assert_eq!(linked.links[0].key, "a");
    assert_eq!(linked.body, "See [other](./ref/a)");
}

#[tokio::test]
async fn system_card_editors_grant_nothing_and_can_only_be_cleared() {
    for adopted in [false, true] {
        check_system_card_editors_grant_nothing_and_can_only_be_cleared(adopted).await;
    }
}

async fn check_system_card_editors_grant_nothing_and_can_only_be_cleared(adopted: bool) {
    let s = stores().await;
    s.settings.seed_default_agent_types().await.expect("types");
    living_writer(&s.settings, "aaaaaa", "napier", "orch").await;
    let claim = hylla_settings::claim_board_name(s._dir.path(), "napier").expect("hold");
    let board = Board::new(&s.work, &s.settings).with_claim(&claim);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let declared = board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    for by in [developer(), Author::new("napier").expect("orch")] {
        let made = system_card(&s, by.as_str(), adopted).await;
        let named = s
            .work
            .change_card(
                &made,
                CardChange {
                    editors: Some(vec!["librarian".into()]),
                    ..CardChange::default()
                },
                Vec::new(),
                ChangeLine {
                    author: agent(),
                    body: "Old editor list".into(),
                    change: BoardChange::Editors {
                        added: vec!["librarian".into()],
                        removed: Vec::new(),
                    },
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("stored editor");
        let before = s.work.high_water().await.expect("before");
        let err = board
            .edit(&named, &librarian(), None, Some("No".into()), &limits)
            .await
            .expect_err("no named grant");
        assert!(!err.to_string().contains("librarian"));
        let err = board
            .set_editors(&named, &librarian(), Vec::new())
            .await
            .expect_err("not allowed to clear");
        assert!(
            err.to_string().contains("Only the developer or an orch"),
            "{err}"
        );
        let err = board
            .set_editors(&named, &by, vec!["reader".into()])
            .await
            .expect_err("cannot grant");
        assert!(err.to_string().contains("cannot name editors"), "{err}");
        assert_eq!(s.work.high_water().await.expect("after"), before);
        let cleared = board
            .set_editors(&named, &by, Vec::new())
            .await
            .expect("clear");
        assert!(cleared.editors.is_empty());
        let history = lines(&s, &made).await;
        assert!(
            history
                .iter()
                .any(|line| line.author == by
                    && line.body == "Cleared the system card's editor list.")
        );
    }
}

#[tokio::test]
async fn the_current_orch_type_edits_an_ended_builders_card_under_its_own_name() {
    let s = stores().await;
    let db = &s.settings;
    db.seed_default_agent_types().await.expect("types");
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let maker = living_writer(db, "aaaaaa", "scribe", "builder").await;
    let made = card_by(&s, "made", "ready", Author::new("scribe").expect("author")).await;
    let ended = time::OffsetDateTime::UNIX_EPOCH + time::Duration::SECOND;
    db.agent_record_mark_ended(&maker, ended)
        .await
        .expect("ended");
    let holder = living_writer(db, "bbbbbb", "napier", "orch").await;
    let claim = hylla_settings::claim_board_name(s._dir.path(), "napier").expect("hold");
    let board = Board::new(&s.work, db).with_claim(&claim);
    let orch = Author::new("napier").expect("author");
    let edited = board
        .edit(&made, &orch, Some("Updated".into()), None, &limits)
        .await
        .expect("orch edits title");
    assert_eq!(edited.title.as_deref(), Some("Updated"));
    let other = card(&s, "other", "ready").await;
    let links = hylla_work::ItemLinks {
        links: vec![hylla_work::NewLink {
            key: "a".into(),
            target: hylla_work::NewLinkTarget::Card(other.id),
        }],
        ..Default::default()
    };
    let linked = board
        .edit_with_links(
            &edited,
            &orch,
            None,
            Some("See [other](./ref/a)".into()),
            Some(links),
            &limits,
        )
        .await
        .expect("orch edits linked text");
    assert_eq!(linked.body, "See [other](./ref/a)");
    assert_eq!(linked.links[0].key, "a");
    let history = lines(&s, &made).await;
    assert_eq!(history.len(), 2);
    assert!(history.iter().all(|line| line.author == orch));
    let personal = card_by(&s, "personal", "ready", developer()).await;
    let refused = board
        .edit(&personal, &orch, None, Some("No".into()), &limits)
        .await
        .expect_err("developer only");
    assert_eq!(
        refused.to_string(),
        "Only developer, who made this card, can change its title or text. Add a comment instead. Nothing was changed"
    );
    db.seed_default_board_settled().await.expect("settled");
    let drop_open = board
        .edit_with_links(
            &linked,
            &orch,
            None,
            Some("No".into()),
            Some(hylla_work::ItemLinks::none()),
            &limits,
        )
        .await
        .expect_err("open link");
    assert!(matches!(drop_open, BoardControlError::LinkDropOpen { .. }));
    let delegate = board
        .set_editors(&linked, &orch, vec!["reader".into()])
        .await
        .expect_err("only maker");
    assert!(matches!(delegate, BoardControlError::EditorsRefused { .. }));
    db.agent_record_mark_ended(&holder, ended)
        .await
        .expect("ended orch");
    let refused = board
        .edit(&linked, &orch, None, Some("No".into()), &limits)
        .await
        .expect_err("ended even with claim");
    assert!(
        matches!(refused, BoardControlError::NotTheAuthor { .. }),
        "{refused:?}"
    );
    assert_eq!(lines(&s, &made).await.len(), 2);
}

#[tokio::test]
async fn only_the_exact_held_name_and_exact_orch_type_grant_edits() {
    let s = stores().await;
    let db = &s.settings;
    db.seed_default_agent_types().await.expect("types");
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let made = card_by(
        &s,
        "another",
        "ready",
        Author::new("scribe").expect("maker"),
    )
    .await;
    let mut kind = db
        .agent_type_get_by_name("orch")
        .await
        .expect("read")
        .expect("orch")
        .declaration;
    kind.name = "Orch".into();
    kind.profile.clear();
    db.agent_type_upsert(None, &kind.stated())
        .await
        .expect("case variant");
    living_writer(db, "eeeeee", "upper", "Orch").await;
    living_writer(db, "cccccc", "napier", "builder").await;
    living_writer(db, "dddddd", "orch9", "builder").await;
    for name in ["napier", "orch9", "unrecorded", "upper"] {
        let claim = hylla_settings::claim_board_name(s._dir.path(), name).expect("hold");
        let board = Board::new(&s.work, db).with_claim(&claim);
        let by = Author::new(name).expect("writer");
        let refused = board
            .edit(&made, &by, None, Some("No".into()), &limits)
            .await
            .expect_err(name);
        assert_eq!(
            refused.to_string(),
            "Only scribe, who made this card, can change its title or text unless the writer is an orch. Add a comment instead. Nothing was changed"
        );
    }
    living_writer(db, "ffffff", "lead", "orch").await;
    db.setting_set(
        hylla_settings::BOARD_ALIASES_KEY,
        &serde_json::json!({"aliases": {"old": "lead"}}),
    )
    .await
    .expect("alias");
    let lead = Author::new("lead").expect("writer");
    let old = Author::new("old").expect("alias");
    let claim = hylla_settings::claim_board_name(s._dir.path(), "lead").expect("hold");
    let board = Board::new(&s.work, db).with_claim(&claim);
    let refused = board
        .edit(&made, &old, None, Some("No".into()), &limits)
        .await
        .expect_err("alias not held");
    assert!(
        matches!(refused, BoardControlError::NotTheAuthor { .. }),
        "{refused:?}"
    );
    let refused = Board::new(&s.work, db)
        .edit(&made, &lead, None, Some("No".into()), &limits)
        .await
        .expect_err("no claim");
    assert!(
        matches!(refused, BoardControlError::NotTheAuthor { .. }),
        "{refused:?}"
    );
    let other = hylla_settings::claim_board_name(s._dir.path(), "napier").expect("builder hold");
    let refused = Board::new(&s.work, db)
        .with_claim(&other)
        .edit(&made, &lead, None, Some("No".into()), &limits)
        .await
        .expect_err("another claim");
    assert!(
        matches!(refused, BoardControlError::NotTheAuthor { .. }),
        "{refused:?}"
    );
    assert!(lines(&s, &made).await.is_empty());
}

#[tokio::test]
async fn an_orch_cannot_edit_the_persons_card_under_their_current_name() {
    let s = stores().await;
    s.settings.seed_default_agent_types().await.expect("types");
    let original = card_by(&s, "before", "ready", developer()).await;
    s.settings
        .setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"developer": "person"}}),
        )
        .await
        .expect("renamed developer");
    living_writer(&s.settings, "aaaaaa", "napier", "orch").await;
    let personal = card_by(
        &s,
        "personal",
        "ready",
        Author::new("person").expect("author"),
    )
    .await;
    let claim = hylla_settings::claim_board_name(s._dir.path(), "napier").expect("hold");
    let board = Board::new(&s.work, &s.settings).with_claim(&claim);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    for card in [&original, &personal] {
        let refused = board
            .edit(
                card,
                &Author::new("napier").expect("author"),
                None,
                Some("No".into()),
                &limits,
            )
            .await
            .expect_err("still the person's card");
        assert_eq!(
            refused.to_string(),
            "Only person, who made this card, can change its title or text. Add a comment instead. Nothing was changed"
        );
    }
    board
        .edit(&personal, &developer(), None, Some("Yes".into()), &limits)
        .await
        .expect("the maker keeps the right");
}

#[tokio::test]
async fn the_person_and_an_agent_cannot_rewrite_each_others_cards() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let mine = card_by(&s, "mine", "drafts", developer()).await;
    let theirs = card(&s, "theirs", "ready").await;
    let before = s.work.high_water().await.expect("mark before");
    for (shown, by, maker) in [
        (&theirs, developer(), "orchestrator"),
        (&mine, agent(), hylla_work::DEVELOPER),
    ] {
        let refused = board
            .edit(
                &now(&s, shown).await,
                &by,
                Some("Taken over".to_owned()),
                Some("Other words".to_owned()),
                &limits,
            )
            .await
            .expect_err("not the maker");
        assert!(
            matches!(&refused, BoardControlError::NotTheAuthor { maker: m, .. } if m == maker),
            "{refused:?}"
        );
        assert!(
            refused.to_string().contains(&format!(
                "Only {maker}, who made this card, can change its title or text"
            )),
            "{refused}"
        );
        assert!(!refused.to_string().contains("unless the writer"));
        let with_links = board
            .edit_with_links(
                &now(&s, shown).await,
                &by,
                None,
                Some("Other words".to_owned()),
                Some(hylla_work::ItemLinks::default()),
                &limits,
            )
            .await
            .expect_err("not the maker, links or not");
        assert!(
            matches!(with_links, BoardControlError::NotTheAuthor { .. }),
            "{with_links:?}"
        );
    }
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
    let edited = board
        .edit(
            &now(&s, &mine).await,
            &developer(),
            Some("My own idea".to_owned()),
            Some("Written further".to_owned()),
            &limits,
        )
        .await
        .expect("the maker edits");
    assert_eq!(edited.title.as_deref(), Some("My own idea"));
    assert_eq!(edited.body, "Written further");
    assert!(
        lines(&s, &mine)
            .await
            .last()
            .is_some_and(|l| l.to.is_empty()),
        "an edit inside Drafts reaches no one"
    );
}

/// A name taken over by a new session after the maker's ended is someone
/// else: one name with a different id is refused, the same id is the maker.
#[tokio::test]
async fn a_new_session_under_the_makers_name_is_not_the_maker() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let made = card_by(&s, "made", "ready", agent().with_id("session-one")).await;
    let refused = board
        .edit(
            &now(&s, &made).await,
            &agent().with_id("session-two"),
            Some("Taken over".to_owned()),
            None,
            &limits,
        )
        .await
        .expect_err("another session under the same name");
    assert!(
        matches!(&refused, BoardControlError::NotTheAuthor { maker, .. } if maker == "orchestrator"),
        "{refused:?}"
    );
    let edited = board
        .edit(
            &now(&s, &made).await,
            &agent().with_id("session-one"),
            Some("Still mine".to_owned()),
            None,
            &limits,
        )
        .await
        .expect("the maker's own session");
    assert_eq!(edited.title.as_deref(), Some("Still mine"));
}

/// A kind and a colour must be declared; an undeclared one is refused naming
/// the board's own, and nothing is written.
#[tokio::test]
async fn kind_and_colour_come_from_the_declarations() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "ready").await;
    let styled = board
        .style(
            &now(&s, &a).await,
            &developer(),
            Some(Some("question".to_owned())),
            Some(Some("teal".to_owned())),
        )
        .await
        .expect("style");
    assert_eq!(
        (styled.card_kind.as_deref(), styled.colour.as_deref()),
        (Some("question"), Some("teal"))
    );
    let before = s.work.high_water().await.expect("mark");
    let refused = board
        .style(
            &now(&s, &a).await,
            &developer(),
            Some(Some("bug".to_owned())),
            None,
        )
        .await
        .expect_err("undeclared kind");
    let BoardControlError::Settings(e) = &refused else {
        panic!("{refused:?}");
    };
    let SettingsError::UnknownBoardDeclaration { declared, .. } = e.as_ref() else {
        panic!("{e:?}");
    };
    assert!(
        declared.contains(&"Question (question)".to_owned()),
        "{declared:?}"
    );
    assert!(
        board
            .style(
                &now(&s, &a).await,
                &developer(),
                None,
                Some(Some("chartreuse".to_owned()))
            )
            .await
            .is_err()
    );
    assert_eq!(s.work.high_water().await.expect("mark"), before);
    let cleared = board
        .style(&now(&s, &a).await, &developer(), Some(None), Some(None))
        .await
        .expect("clear");
    assert_eq!((cleared.card_kind, cleared.colour), (None, None));
}

/// A column is removed only once it holds no card, archived ones included;
/// the refusal names each card by title.
#[tokio::test]
async fn a_column_with_cards_cannot_be_removed() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    s.settings
        .board_column_add("review", Some("In review"))
        .await
        .expect("add");
    let a = card(&s, "a", "review").await;
    board
        .archive(&now(&s, &a).await, &developer(), true)
        .await
        .expect("archive");
    let refused = board
        .remove_column("review", &developer())
        .await
        .expect_err("held");
    let BoardControlError::ColumnNotEmpty { column, cards, ids } = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(column, "In review");
    assert_eq!(cards, &["“Card a”".to_owned()]);
    assert_eq!(ids, std::slice::from_ref(&a.id));
    assert!(refused.to_string().contains("“Card a”"));

    board
        .place(&now(&s, &a).await, &developer(), "backlog", None)
        .await
        .expect("move it out");
    board
        .remove_column("review", &developer())
        .await
        .expect("now empty");
    assert!(matches!(
        board.remove_column("review", &developer()).await,
        Err(BoardControlError::Settings(_))
    ));
}

/// Two writers placing from the same read: one lands, the other is refused as
/// drift and its order never lands.
#[tokio::test]
async fn racing_placements_from_one_read_land_once() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    board
        .place(&now(&s, &a).await, &developer(), "backlog", Some(0))
        .await
        .expect("first order");
    let a_read = now(&s, &a).await;
    let b_read = now(&s, &b).await;
    board
        .place(&b_read, &developer(), "ready", None)
        .await
        .expect("b moves");
    // `b_read` is the version before the move.
    let stale = board
        .place(&b_read, &developer(), "done", None)
        .await
        .expect_err("stale card");
    assert!(
        matches!(&stale, BoardControlError::Work(e) if matches!(**e, WorkError::Drift { .. })),
        "{stale:?}"
    );
    assert_eq!(now(&s, &b).await.column.as_deref(), Some("ready"));
    // `a_read` is still current, so it moves.
    board
        .place(&a_read, &developer(), "ready", Some(5))
        .await
        .expect("a moves");
}

/// Writers racing from one read, through two handles on one `work.db`: of
/// moves of one card version exactly one lands; of reorders of one column,
/// each made from the same order, exactly one lands and the rest are drift,
/// so no placement silently overwrites another.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_writers_through_two_handles_land_exactly_once() {
    use std::sync::Arc;
    use tokio::sync::Barrier;
    const RACERS: usize = 12;

    let s = stores().await;
    let path = Utf8PathBuf::from_path_buf(s._dir.path().join("work.db")).expect("utf8");
    let second = WorkGraph::open_at(&path, &cascade()).await.expect("second");
    let handles = Arc::new([s.work, second]);
    let settings = s.settings.clone();
    let columns = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let mut cards = Vec::new();
    for i in 0..RACERS {
        let made = handles[0]
            .create_card(
                NewCard {
                    key: format!("c{i}"),
                    author: agent(),
                    title: format!("Card {i}"),
                    column: "backlog".to_owned(),
                    body: "x".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        cards.push(made);
    }
    Board::new(&handles[0], &settings)
        .place(&cards[0], &developer(), "backlog", Some(0))
        .await
        .expect("an order to race over");

    // Each racer moves ANOTHER card to the top: every placement reads the
    // same order node, so each new list drops every rival's. The first card
    // is on top already, so moving it would land nothing to race.
    let barrier = Arc::new(Barrier::new(RACERS - 1));
    let mut tasks = Vec::new();
    for (i, card) in cards.iter().enumerate().skip(1) {
        let (handles, settings, barrier) =
            (Arc::clone(&handles), settings.clone(), Arc::clone(&barrier));
        let card = handles[i % 2].node(&card.id).await.expect("read");
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            let id = card.id.clone();
            let placed = Board::new(&handles[i % 2], &settings)
                .place(&card, &developer(), "backlog", Some(0))
                .await;
            (id, placed)
        }));
    }
    let mut landed = std::collections::BTreeSet::new();
    for task in tasks {
        match task.await.expect("racer") {
            (id, Ok(_)) => {
                landed.insert(id);
            }
            (_, Err(BoardControlError::Work(e))) if matches!(*e, WorkError::Drift { .. }) => {}
            (_, Err(other)) => panic!("a racer failed other than as drift: {other:?}"),
        }
    }
    assert!(!landed.is_empty(), "at least one placement lands");
    let list = handles[0]
        .column_order("backlog")
        .await
        .expect("read")
        .expect("ordered")
        .order
        .expect("list");
    let lines_written = {
        let head = handles[0].head().await.expect("head");
        cards
            .iter()
            .map(|c| {
                head.sources_into(&c.id, WorkEdgeKind::On)
                    .iter()
                    .filter(|id| head.node(id).expect("entry").change.is_some())
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!(
        lines_written,
        landed.len() + 1,
        "a line for each placement that landed, and for none that did not"
    );
    assert_eq!(
        list.len(),
        RACERS,
        "every card in the column is in its order once"
    );
    // Each landed card went on top of the list it was placed in, so together
    // they hold the top places; a list made before a rival's landing and
    // written after it would push that rival's card back down.
    let top: std::collections::BTreeSet<NodeId> = list[..landed.len()].iter().cloned().collect();
    assert_eq!(
        top, landed,
        "every placement that landed is still where it was put: none was overwritten by a list made before it"
    );

    // One card version moved by every racer: exactly one move lands.
    let target = handles[0].node(&cards[1].id).await.expect("read");
    let barrier = Arc::new(Barrier::new(RACERS));
    let mut tasks = Vec::new();
    for i in 0..RACERS {
        let (handles, settings, barrier, target) = (
            Arc::clone(&handles),
            settings.clone(),
            Arc::clone(&barrier),
            target.clone(),
        );
        let column = if i % 2 == 0 { "ready" } else { "done" };
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            Board::new(&handles[i % 2], &settings)
                .place(&target, &developer(), column, None)
                .await
        }));
    }
    let mut moved = 0;
    for task in tasks {
        match task.await.expect("mover") {
            Ok(_) => moved += 1,
            Err(BoardControlError::Work(e)) if matches!(*e, WorkError::Drift { .. }) => {}
            Err(other) => panic!("a mover failed other than as drift: {other:?}"),
        }
    }
    assert_eq!(moved, 1, "one move of one card version");
}

/// A new list made from an order that has changed since is refused as drift
/// and lands nothing, and so is one made where no order was read but one now
/// exists: the person's placement is never overwritten by an older view.
#[tokio::test]
async fn a_list_made_from_an_order_since_changed_is_refused() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    let c = card(&s, "c", "backlog").await;
    board
        .place(&now(&s, &a).await, &developer(), "backlog", Some(0))
        .await
        .expect("first order");
    let stale = s
        .work
        .column_order("backlog")
        .await
        .expect("read")
        .expect("ordered");
    board
        .place(&now(&s, &b).await, &developer(), "backlog", Some(0))
        .await
        .expect("b on top");
    let declared = board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let line = || ChangeLine {
        author: developer(),
        body: "Moved.".to_owned(),
        change: BoardChange::Reordered {
            column: "backlog".to_owned(),
            position: 0,
        },
        to: Vec::new(),
    };
    let before = s.work.high_water().await.expect("mark");
    for (read, said) in [
        (
            Some(stale),
            "another writer reordered the column backlog first",
        ),
        (None, "another writer put the column backlog in order first"),
    ] {
        let refused = s
            .work
            .change_card(
                &now(&s, &c).await,
                CardChange::default(),
                vec![OrderWrite {
                    column: "backlog".to_owned(),
                    read,
                    cards: vec![c.id.clone(), a.id.clone(), b.id.clone()],
                }],
                line(),
                &declared,
            )
            .await
            .expect_err("made from an older order");
        assert!(
            matches!(&refused, WorkError::Drift { what, .. } if what == said),
            "the refusal names the order that clashed, not the card: {refused}"
        );
    }
    assert_eq!(
        s.work.high_water().await.expect("mark"),
        before,
        "nothing landed"
    );
    assert_eq!(order_of(&s, "backlog").await[0], b.id, "b keeps the top");
}

/// An entry carries its own label and notify flag; a label on a kind that
/// is no entry is refused.
#[tokio::test]
async fn an_entry_carries_its_label_and_notify_flag() {
    let s = stores().await;
    let a = card(&s, "a", "ready").await;
    let entry = s
        .work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "note".to_owned(),
                author: agent(),
                body: "fyi".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
            EntryMeta {
                label: Some("note".to_owned()),
                notify: Some(false),
            },
        )
        .await
        .expect("entry");
    let read = s.work.node(&entry.id).await.expect("read");
    assert_eq!(read.label.as_deref(), Some("note"));
    assert_eq!(read.notify, Some(false));
    let refused = s
        .work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "run".to_owned(),
                author: agent(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
            EntryMeta {
                label: Some("note".to_owned()),
                notify: None,
            },
        )
        .await
        .expect_err("a run is no entry");
    assert!(
        matches!(refused, WorkError::EntryMetaNotTaken { .. }),
        "{refused:?}"
    );
    assert!(matches!(
        hylla_work::check_entry_label(&s.settings, Some("nope")).await,
        Err(SettingsError::UnknownBoardDeclaration { .. })
    ));
    assert_eq!(
        hylla_work::check_entry_label(&s.settings, Some("escalation"))
            .await
            .expect("declared")
            .as_deref(),
        Some("Escalation"),
        "the words the board shows for the label"
    );
}

/// A removal and moves into the same column, racing through two handles:
/// whichever lands first, no card is ever left in a column the board no
/// longer has, a removal and a move into the column never both succeed, and
/// a removal that a card beat is refused with the column as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_column_removal_racing_moves_never_strands_a_card() {
    use std::sync::Arc;
    use tokio::sync::Barrier;
    const ROUNDS: usize = 30;
    const MOVERS: usize = 4;

    let s = stores().await;
    let path = Utf8PathBuf::from_path_buf(s._dir.path().join("work.db")).expect("utf8");
    let second = WorkGraph::open_at(&path, &cascade()).await.expect("second");
    let handles = Arc::new([s.work, second]);
    let settings = s.settings.clone();
    let mut refused = 0;
    for round in 0..ROUNDS {
        let column = format!("review-{round}");
        settings
            .board_column_add(&column, Some("In review"))
            .await
            .expect("add");
        settings
            .board_column_set_colour(&column, Some("blue"))
            .await
            .expect("colour");
        let declared = board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let mut cards = Vec::new();
        for m in 0..MOVERS {
            cards.push(
                handles[0]
                    .create_card(
                        NewCard {
                            key: format!("r{round}-{m}"),
                            author: agent(),
                            title: format!("Card {round}-{m}"),
                            column: "backlog".to_owned(),
                            body: "x".to_owned(),
                            to: Vec::new(),
                        },
                        &declared,
                    )
                    .await
                    .expect("card"),
            );
        }
        let barrier = Arc::new(Barrier::new(MOVERS + 1));
        let mut movers = Vec::new();
        for (m, card) in cards.into_iter().enumerate() {
            let (handles, settings, barrier, column) = (
                Arc::clone(&handles),
                settings.clone(),
                Arc::clone(&barrier),
                column.clone(),
            );
            movers.push(tokio::spawn(async move {
                barrier.wait().await;
                Board::new(&handles[m % 2], &settings)
                    .place(&card, &developer(), &column, None)
                    .await
            }));
        }
        let remover = {
            let (handles, settings, barrier, column) = (
                Arc::clone(&handles),
                settings.clone(),
                Arc::clone(&barrier),
                column.clone(),
            );
            tokio::spawn(async move {
                barrier.wait().await;
                Board::new(&handles[1], &settings)
                    .remove_column(&column, &developer())
                    .await
            })
        };
        let mut moved = 0;
        for mover in movers {
            if mover.await.expect("mover").is_ok() {
                moved += 1;
            }
        }
        let removal = remover.await.expect("remover");
        if matches!(removal, Err(BoardControlError::ColumnNotEmpty { .. })) {
            refused += 1;
        }
        assert!(
            !(removal.is_ok() && moved > 0),
            "round {round}: the removal and {moved} moves into {column} all answered ok"
        );
        let now = board_columns(&settings).await.expect("columns");
        let head = handles[0].head().await.expect("head");
        let mut held = 0;
        for id in head.ids_of(WorkNodeKind::Card) {
            let Some(in_column) = head.column_of(&id).expect("column") else {
                continue;
            };
            assert!(
                now.get(&in_column).is_ok(),
                "round {round}: card {id} is in {in_column}, which the board no longer has ({removal:?}, {moved} moved)"
            );
            if in_column == column {
                held += 1;
            }
        }
        if held > 0 {
            let kept = now.get(&column).expect("kept");
            assert_eq!(kept.label.as_deref(), Some("In review"), "put back whole");
            assert_eq!(kept.colour.as_deref(), Some("blue"), "put back whole");
        }
    }
    eprintln!("{refused} of {ROUNDS} removals were refused by a card that arrived");
}

/// New cards racing a removal of their column, each made as every surface
/// makes one: checked against the columns read before, then written. No card
/// is left in a column the board no longer has, and the removal and a new
/// card in the column never both succeed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_column_removal_racing_new_cards_never_strands_one() {
    use std::sync::Arc;
    use tokio::sync::Barrier;
    const ROUNDS: usize = 30;
    const MAKERS: usize = 4;

    let s = stores().await;
    let path = Utf8PathBuf::from_path_buf(s._dir.path().join("work.db")).expect("utf8");
    let second = WorkGraph::open_at(&path, &cascade()).await.expect("second");
    let handles = Arc::new([s.work, second]);
    let settings = s.settings.clone();
    let mut refused = 0;
    for round in 0..ROUNDS {
        let column = format!("intake-{round}");
        settings.board_column_add(&column, None).await.expect("add");
        let barrier = Arc::new(Barrier::new(MAKERS + 1));
        let mut makers = Vec::new();
        for m in 0..MAKERS {
            let (handles, settings, barrier, column) = (
                Arc::clone(&handles),
                settings.clone(),
                Arc::clone(&barrier),
                column.clone(),
            );
            makers.push(tokio::spawn(async move {
                let columns = board_columns(&settings).await.expect("columns");
                let declared = columns.declared().expect("declared");
                barrier.wait().await;
                handles[m % 2]
                    .create_card(
                        NewCard {
                            key: format!("n{round}-{m}"),
                            author: agent(),
                            title: format!("New {round}-{m}"),
                            column: column.clone(),
                            body: "x".to_owned(),
                            to: Vec::new(),
                        },
                        &declared,
                    )
                    .await
            }));
        }
        let remover = {
            let (handles, settings, barrier, column) = (
                Arc::clone(&handles),
                settings.clone(),
                Arc::clone(&barrier),
                column.clone(),
            );
            tokio::spawn(async move {
                barrier.wait().await;
                Board::new(&handles[1], &settings)
                    .remove_column(&column, &developer())
                    .await
            })
        };
        let mut made = 0;
        for maker in makers {
            match maker.await.expect("maker") {
                Ok(_) => made += 1,
                Err(WorkError::ColumnGoing { column: going }) => assert_eq!(going, column),
                Err(other) => panic!("round {round}: a new card failed: {other:?}"),
            }
        }
        let removal = remover.await.expect("remover");
        if matches!(removal, Err(BoardControlError::ColumnNotEmpty { .. })) {
            refused += 1;
        }
        assert!(
            !(removal.is_ok() && made > 0),
            "round {round}: the removal and {made} new cards in {column} all answered ok"
        );
        let now = board_columns(&settings).await.expect("columns");
        assert!(
            made == 0 || now.get(&column).is_ok(),
            "round {round}: {made} cards were made in {column}, which the board no longer has"
        );
    }
    eprintln!("{refused} of {ROUNDS} removals were refused by a card that arrived");
}

/// An agent changes the person's columns only with the person's yes to
/// exactly that change: no answer, an answer that is not the person's, a
/// no, or a question naming another change is refused with nothing changed;
/// one answer approves one change, recorded in its card's thread.
#[tokio::test]
async fn an_agents_column_change_needs_the_persons_yes_to_exactly_it() {
    use hylla_work::{ColumnChange, NewQuestion};
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let on = card(&s, "ask", "ready").await;
    let ask = |key: &str, text: &str| NewQuestion {
        key: key.to_owned(),
        author: agent(),
        title: text.to_owned(),
        body: text.to_owned(),
        refs: Vec::new(),
        to: Vec::new(),
        terminal: None,
    };
    let rename = ColumnChange::Rename {
        name: "backlog".to_owned(),
        label: Some("Later".to_owned()),
    };
    let label_of = |name: &'static str| {
        let settings = s.settings.clone();
        async move {
            board_columns(&settings)
                .await
                .expect("columns")
                .get(name)
                .expect("column")
                .label
                .clone()
        }
    };
    let before = label_of("backlog").await;

    // Not an answer at all.
    let not_approved = |e: &BoardControlError| matches!(e, BoardControlError::NotApproved { .. });
    let e = board
        .change_column_approved(&rename, &on.id, &agent())
        .await
        .expect_err("a card is no answer");
    assert!(not_approved(&e), "{e:?}");

    // The person's no, with the reason, goes back to the asker.
    let q_no = s
        .work
        .ask(
            &on.id,
            ask("q-no", "May I rename backlog to Later?"),
            &limits,
            &[],
        )
        .await
        .expect("ask");
    let no = s
        .work
        .answer(&q_no, developer(), "No, keep it: I search for it by name")
        .await
        .expect("answer");
    let e = board
        .change_column_approved(&rename, &no.id, &agent())
        .await
        .expect_err("a no approves nothing");
    assert!(not_approved(&e), "{e:?}");
    assert!(e.to_string().contains("I search for it by name"), "{e}");

    // A yes that is not the person's.
    let q_agent = s
        .work
        .ask(
            &on.id,
            ask("q-agent", "May I rename backlog to Later?"),
            &limits,
            &[],
        )
        .await
        .expect("ask");
    let agents = s
        .work
        .answer(&q_agent, agent(), "yes")
        .await
        .expect("answer");
    let e = board
        .change_column_approved(&rename, &agents.id, &agent())
        .await
        .expect_err("not the person");
    assert!(e.to_string().contains("not the person"), "{e}");

    // The person's yes to another change.
    let q_other = s
        .work
        .ask(&on.id, ask("q-other", "May I hide backlog?"), &limits, &[])
        .await
        .expect("ask");
    let other = s
        .work
        .answer(&q_other, developer(), "Yes")
        .await
        .expect("answer");
    let e = board
        .change_column_approved(&rename, &other.id, &agent())
        .await
        .expect_err("another change");
    assert!(e.to_string().contains("“rename”"), "{e}");
    let e = board
        .change_column_approved(
            &ColumnChange::Rename {
                name: "backlog".to_owned(),
                label: Some("Someday".to_owned()),
            },
            &other.id,
            &agent(),
        )
        .await
        .expect_err("other words");
    assert!(not_approved(&e), "{e:?}");
    assert_eq!(label_of("backlog").await, before, "nothing changed yet");

    // The person's yes to exactly this change: it lands once.
    let q_yes = s
        .work
        .ask(
            &on.id,
            ask("q-yes", "May I rename the column backlog to Later?"),
            &limits,
            &[],
        )
        .await
        .expect("ask");
    let yes = s
        .work
        .answer(&q_yes, developer(), "Yes, go ahead.")
        .await
        .expect("answer");
    board
        .change_column_approved(&rename, &yes.id, &agent())
        .await
        .expect("approved");
    assert_eq!(label_of("backlog").await.as_deref(), Some("Later"));
    let recorded = {
        let head = s.work.head().await.expect("head");
        head.sources_into(&on.id, WorkEdgeKind::On)
            .iter()
            .map(|id| head.node(id).expect("entry"))
            .filter(|n| n.kind == WorkNodeKind::Comment && n.author == agent())
            .collect::<Vec<_>>()
    };
    assert_eq!(recorded.len(), 1, "the use is a line in the card's thread");
    assert_eq!(recorded[0].links.len(), 1, "the note links to the approval");
    assert_eq!(recorded[0].links[0].key, "approval");
    assert_eq!(
        recorded[0].links[0].target,
        hylla_work::LinkTarget::Comment {
            id: yes.id.clone(),
            card: Some(on.id.clone()),
        }
    );
    assert!(recorded[0].body.contains("[their answer](./ref/approval)"));
    assert!(!recorded[0].body.contains("hylla.work@"));
    assert_eq!(recorded[0].notify, Some(false));
    assert!(
        recorded[0].to.is_empty(),
        "a column change is sent to no one"
    );

    let e = board
        .change_column_approved(
            &ColumnChange::Rename {
                name: "backlog".to_owned(),
                label: Some("Later".to_owned()),
            },
            &yes.id,
            &agent(),
        )
        .await
        .expect_err("one answer, one change");
    assert!(matches!(e, BoardControlError::ApprovalUsed { .. }), "{e:?}");

    // Removal and reorder name their columns the same way.
    s.settings
        .board_column_add("spare", None)
        .await
        .expect("add");
    let q_rm = s
        .work
        .ask(
            &on.id,
            ask("q-rm", "Remove the column spare?"),
            &limits,
            &[],
        )
        .await
        .expect("ask");
    let rm = s
        .work
        .answer(&q_rm, developer(), "yes")
        .await
        .expect("answer");
    board
        .change_column_approved(
            &ColumnChange::Remove {
                name: "spare".to_owned(),
            },
            &rm.id,
            &agent(),
        )
        .await
        .expect("removed");
    assert!(
        board_columns(&s.settings)
            .await
            .expect("columns")
            .get("spare")
            .is_err()
    );
}

/// The person's yes to one question naming one column change.
async fn yes_to_rename(s: &Stores, on: &NodeId, key: &str, label: &str) -> NodeId {
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let text = format!("May I rename the column backlog to {label}?");
    let question = s
        .work
        .ask(
            on,
            hylla_work::NewQuestion {
                key: key.to_owned(),
                author: agent(),
                title: text.clone(),
                body: text,
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits,
            &[],
        )
        .await
        .expect("ask");
    s.work
        .answer(&question, developer(), "yes")
        .await
        .expect("answer")
        .id
}

/// One yes makes one change. Two claims of the same yes, raced, leave exactly
/// one change made, every round; the other is told the yes was used.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_claims_of_one_yes_racing_make_exactly_one_change() {
    use hylla_work::ColumnChange;
    const ROUNDS: usize = 24;
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let on = card(&s, "race", "ready").await;
    let mut outcomes = Vec::new();
    for round in 0..ROUNDS {
        let label = format!("L{round}");
        let yes = yes_to_rename(&s, &on.id, &format!("q-race-{round}"), &label).await;
        let rename = ColumnChange::Rename {
            name: "backlog".to_owned(),
            label: Some(label),
        };
        let by = agent();
        let (first, second) = tokio::join!(
            board.change_column_approved(&rename, &yes, &by),
            board.change_column_approved(&rename, &yes, &by),
        );
        let used = |e: &BoardControlError| matches!(e, BoardControlError::ApprovalUsed { .. });
        outcomes.push(match (&first, &second) {
            (Ok(_), Err(e)) | (Err(e), Ok(_)) if used(e) => "one",
            (Ok(_), Ok(_)) => "both",
            _ => panic!("round {round}: first {first:?}, second {second:?}"),
        });
    }
    assert_eq!(outcomes, vec!["one"; ROUNDS]);
}

/// A yes spent before every claim shared one key, its line keyed
/// `column-approval:`, is still spent.
#[tokio::test]
async fn a_yes_spent_under_the_old_column_key_approves_nothing() {
    use hylla_work::ColumnChange;
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let on = card(&s, "kinds", "ready").await;
    let rename = ColumnChange::Rename {
        name: "backlog".to_owned(),
        label: Some("Never".to_owned()),
    };

    let legacy = yes_to_rename(&s, &on.id, "q-legacy", "Never").await;
    let key = format!(
        "column-approval:{}",
        s.work.key_of(&legacy).await.expect("key")
    );
    s.work
        .create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key,
                author: agent(),
                body: "Changed the board's columns, as the person approved.".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, on.id.clone())],
            EntryMeta {
                label: None,
                notify: Some(false),
            },
        )
        .await
        .expect("a line spent under the column key");
    let refused = board
        .change_column_approved(&rename, &legacy, &agent())
        .await;
    assert!(
        matches!(refused, Err(BoardControlError::ApprovalUsed { .. })),
        "{refused:?}"
    );
    assert_ne!(
        board_columns(&s.settings)
            .await
            .expect("columns")
            .get("backlog")
            .expect("backlog")
            .label
            .as_deref(),
        Some("Never"),
        "nothing changed"
    );
}

/// A change refused because another writer got there first says what that
/// writer changed: a style, a pin, a move, an edit, an archive, or the card
/// going. Each refusal writes nothing.
#[tokio::test]
async fn a_clash_names_what_the_other_writer_changed() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let what = |e: BoardControlError| match e {
        BoardControlError::Work(w) => match *w {
            WorkError::Drift { what, .. } => what,
            other => panic!("not a clash: {other:?}"),
        },
        other => panic!("not a clash: {other:?}"),
    };

    let read = card(&s, "styled", "backlog").await;
    board
        .style(&read, &agent(), Some(Some("note".to_owned())), None)
        .await
        .expect("style");
    let e = board
        .pin(&read, &developer(), true)
        .await
        .expect_err("pinned what was styled since");
    assert_eq!(what(e), "another writer changed its kind or colour first");

    // The person's own card: only its maker edits its text.
    let read = card_by(&s, "pinned", "backlog", developer()).await;
    board.pin(&read, &agent(), true).await.expect("pin");
    let e = board
        .edit(&read, &developer(), Some("New".to_owned()), None, &limits)
        .await
        .expect_err("edited what was pinned since");
    assert_eq!(what(e), "another writer pinned it first");

    let read = card(&s, "moved", "backlog").await;
    board
        .place(&read, &agent(), "ready", None)
        .await
        .expect("move");
    let e = board
        .archive(&read, &developer(), true)
        .await
        .expect_err("archived what was moved since");
    assert_eq!(what(e), "another writer moved it to ready first");

    let read = card(&s, "edited", "backlog").await;
    board
        .edit(
            &read,
            &agent(),
            None,
            Some("other text".to_owned()),
            &limits,
        )
        .await
        .expect("edit");
    board
        .archive(&now(&s, &read).await, &agent(), true)
        .await
        .expect("archive");
    let e = board
        .style(&read, &developer(), None, Some(Some("red".to_owned())))
        .await
        .expect_err("styled what was edited and archived since");
    assert_eq!(
        what(e),
        "another writer archived it and edited its text first"
    );

    let read = card(&s, "gone", "backlog").await;
    let shown = read.uuid.to_string();
    board
        .edit(&read, &agent(), Some("Renamed".to_owned()), None, &limits)
        .await
        .expect("edit");
    let e = s
        .work
        .as_shown(&read.id, &shown)
        .await
        .expect_err("shown an older version");
    assert!(
        matches!(&e, WorkError::Drift { what, .. } if what == "another writer edited its text first"),
        "{e}"
    );
    assert!(
        e.to_string()
            .ends_with(": another writer edited its text first"),
        "the message says it: {e}"
    );

    // Reading again cannot help a version the card never had, so it is no drift.
    let e = s
        .work
        .as_shown(&read.id, "not-a-version")
        .await
        .expect_err("never a version of this card");
    assert!(
        matches!(&e, WorkError::UnknownVersion { version } if version == "not-a-version"),
        "{e:?}"
    );
    assert_eq!(
        e.to_string(),
        "\"not-a-version\" is no version this node ever had"
    );
}

/// A thread that names an entry never on the card, or none while the card has one, is wrong
/// in what was sent, with no other writer in it. Leaving out an entry that landed since is the
/// race, and keeps the drift.
#[tokio::test]
async fn a_thread_never_on_the_card_is_no_drift_and_one_that_landed_since_is() {
    async fn comment_on(s: &Stores, card: &WorkNode, key: &str) -> NodeId {
        s.work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: key.to_owned(),
                    author: agent(),
                    body: "a comment".to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("comment")
            .id
    }
    let s = stores().await;
    let read = card(&s, "threaded", "backlog").await;
    let first = comment_on(&s, &read, "threaded-first").await;
    let never = s
        .work
        .id_for(WorkNodeKind::Comment, "never-written")
        .expect("id");
    for given in [vec![], vec![first.clone(), never]] {
        let thread = std::collections::BTreeSet::from_iter(given);
        let e = s
            .work
            .delete_card_seen(&read, &thread)
            .await
            .expect_err("no such thread");
        assert!(matches!(e, WorkError::ThreadNotAsRead), "{thread:?}: {e:?}");
        assert_eq!(e.to_string(), "the thread given is not the thread as read");
    }

    comment_on(&s, &read, "threaded-second").await;
    let thread = std::collections::BTreeSet::from([first]);
    let e = s
        .work
        .delete_card_seen(&read, &thread)
        .await
        .expect_err("a comment landed after this read");
    assert!(
        matches!(&e, WorkError::Drift { what, .. } if what == "another writer added to or removed from its thread first"),
        "{e:?}"
    );
}

/// How many cards queue for one column while another process holds
/// `work.db`: more than any fixed count of re-reads would let land, since each
/// landing makes every card still queued read the column again.
const QUEUED_CARDS: usize = 15;

/// How long the other process holds `work.db` in the queued-cards test: well
/// inside one wait of the shipped lock policy.
const BRIEF_HOLD: std::time::Duration = std::time::Duration::from_millis(300);

mod real_wait {
    use super::*;

    /// Cards asked for in one column while another process briefly holds
    /// `work.db` all land once it lets go: each one another card beat to the
    /// column reads the column again for as long as the declared lock policy
    /// lets a write wait, never a fixed number of times.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cards_queued_in_one_column_under_a_brief_lock_all_land_within_the_policy() {
        let s = stores().await;
        let columns = board_columns(&s.settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let lock = hylla_test_support::lock::HeldWriteLock::take(&s._dir.path().join("work.db"));
        let creates = futures::future::join_all((0..QUEUED_CARDS).map(|i| {
            let columns = &columns;
            let work = &s.work;
            async move {
                work.create_card(
                    NewCard {
                        key: format!("queued-{i}"),
                        author: agent(),
                        title: format!("Queued {i}"),
                        column: "backlog".to_owned(),
                        body: String::new(),
                        to: Vec::new(),
                    },
                    columns,
                )
                .await
            }
        }));
        let release = async {
            tokio::time::sleep(BRIEF_HOLD).await;
            lock.release();
        };
        let (created, ()) = tokio::join!(creates, release);
        let mut landed = Vec::new();
        for (i, card) in created.into_iter().enumerate() {
            landed.push(
                card.unwrap_or_else(|e| panic!("card {i} was refused: {e:?}"))
                    .id,
            );
        }
        let order = order_of(&s, "backlog").await;
        for id in &landed {
            assert!(order.contains(id), "{id} is in the column: {order:?}");
        }
        assert_eq!(order.len(), QUEUED_CARDS, "{order:?}");
    }
}

/// An agent that adds the person to a card writes the person's one name,
/// [`hylla_work::DEVELOPER`], in the line's change: the app tells "a card was
/// sent to me" by that name and no other.
#[tokio::test]
async fn an_agent_adding_the_person_names_them_developer_in_the_change() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let c = card(&s, "sent", "backlog").await;
    assert!(c.to.is_empty(), "control: the card goes to no one yet");

    let added = board
        .set_recipients(
            &now(&s, &c).await,
            &agent(),
            vec![hylla_work::DEVELOPER.to_owned()],
        )
        .await
        .expect("added");
    assert_eq!(added.to, ["developer"]);
    let said = lines(&s, &c).await;
    assert_eq!(said.len(), 1, "one line");
    assert_eq!(said[0].author.as_str(), "orchestrator");
    assert_eq!(
        said[0].change,
        Some(BoardChange::Recipients {
            added: vec!["developer".to_owned()],
            removed: Vec::new(),
        })
    );
    assert_eq!(
        serde_json::to_value(&said[0].change).expect("json"),
        serde_json::json!({ "action": "recipients", "added": ["developer"] }),
        "as the app reads it"
    );
}

/// A card's own recipients change after it is made, each add and remove
/// with a thread line naming who did it. The line never goes to whom it
/// adds or removes: the card itself is an added recipient's one notice, and
/// a removed one hears nothing more. One who already received the card and
/// is added back is told by the line, once.
/// The list it already has writes nothing; a card changed since it was read
/// is refused.
#[tokio::test]
async fn a_cards_recipients_change_with_a_line_naming_who() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let c = card(&s, "r", "backlog").await;
    assert!(c.to.is_empty());

    let added = board
        .set_recipients(
            &now(&s, &c).await,
            &developer(),
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("added");
    assert_eq!(added.to, ["planner", "builder"]);
    let said = lines(&s, &c).await;
    assert_eq!(said.len(), 1, "one line");
    assert_eq!(said[0].author.as_str(), "developer");
    assert_eq!(said[0].body, "Added planner and builder.");
    assert_eq!(
        said[0].change,
        Some(BoardChange::Recipients {
            added: vec!["planner".to_owned(), "builder".to_owned()],
            removed: Vec::new(),
        })
    );
    assert_eq!(said[0].to, ["orchestrator"], "the defaults hear of it");

    let swapped = board
        .set_recipients(
            &added,
            &developer(),
            vec!["planner".to_owned(), "orchestrator".to_owned()],
        )
        .await
        .expect("swapped");
    assert_eq!(swapped.to, ["planner", "orchestrator"]);
    let said = lines(&s, &c).await;
    assert_eq!(said[1].body, "Added orchestrator. Removed builder.");
    assert!(
        said[1].to.is_empty(),
        "never to whom it adds or removes: {:?}",
        said[1].to
    );

    let same = board
        .set_recipients(
            &swapped,
            &developer(),
            vec!["planner".to_owned(), "orchestrator".to_owned()],
        )
        .await
        .expect("no change");
    assert_eq!(same.to, swapped.to);
    assert_eq!(lines(&s, &c).await.len(), 2, "the same list writes nothing");

    let stale = board
        .set_recipients(&added, &agent(), vec!["planner".to_owned()])
        .await
        .expect_err("a card changed since it was read");
    assert!(
        matches!(&stale, BoardControlError::Work(e) if matches!(**e, WorkError::Drift { .. })),
        "{stale:?}"
    );

    // builder received the card before being removed: added back, the line
    // is their one notice, since the card is theirs already.
    s.work
        .record_receipt(
            &c.id,
            &Author::new("builder").expect("author"),
            hylla_work::ReceiptStage::Received,
        )
        .await
        .expect("receipt");
    let back = board
        .set_recipients(
            &swapped,
            &agent(),
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("added back");
    let said = lines(&s, &c).await;
    assert_eq!(said[2].author.as_str(), "orchestrator");
    assert_eq!(said[2].body, "Added builder. Removed orchestrator.");
    assert_eq!(said[2].to, ["builder"], "told once, by the line");
    assert_eq!(back.to, ["planner", "builder"]);
}

/// A change of who a card goes to says the names it added, by current name:
/// none when the list is the same, none when it only removes, none for an
/// older name of one the card already goes to, and only the new name when it
/// removes one and adds another.
#[tokio::test]
async fn names_held_a_change_names_only_the_names_it_adds() {
    let s = stores().await;
    let sessions = tempfile::tempdir().expect("sessions");
    s.settings
        .board_aliases_set(
            sessions.path(),
            &BoardAliases {
                aliases: [("planner-old".to_owned(), "planner".to_owned())]
                    .into_iter()
                    .collect(),
            },
        )
        .await
        .expect("aliases");
    let board = Board::new(&s.work, &s.settings);
    let c = card(&s, "added", "backlog").await;
    let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

    let first = board
        .set_recipients_outcome(&now(&s, &c).await, &developer(), names(&["planner"]))
        .await
        .expect("to planner");
    assert_eq!(first.added, ["planner"], "control: a first name is added");
    let both = board
        .set_recipients_outcome(&first.card, &developer(), names(&["planner", "reviewer"]))
        .await
        .expect("both");
    assert_eq!(both.added, ["reviewer"]);
    assert_eq!(both.card.to, ["planner", "reviewer"]);

    let same = board
        .set_recipients_outcome(&both.card, &developer(), names(&["planner", "reviewer"]))
        .await
        .expect("no change");
    assert!(same.added.is_empty(), "{:?}", same.added);
    assert_eq!(same.card.to, ["planner", "reviewer"]);
    let old_name = board
        .set_recipients_outcome(
            &same.card,
            &developer(),
            names(&["planner-old", "reviewer"]),
        )
        .await
        .expect("an older name");
    assert!(old_name.added.is_empty(), "{:?}", old_name.added);
    assert_eq!(old_name.card.to, ["planner", "reviewer"]);
    assert_eq!(lines(&s, &c).await.len(), 2, "neither wrote anything");

    let fewer = board
        .set_recipients_outcome(&old_name.card, &developer(), names(&["reviewer"]))
        .await
        .expect("planner off");
    assert!(fewer.added.is_empty(), "{:?}", fewer.added);
    assert_eq!(fewer.card.to, ["reviewer"]);

    let back = board
        .set_recipients_outcome(
            &fewer.card,
            &developer(),
            names(&["reviewer", "planner-old"]),
        )
        .await
        .expect("planner back");
    assert_eq!(back.added, ["planner"], "control: added, by current name");
    assert_eq!(back.card.to, ["reviewer", "planner"]);

    let swap = board
        .set_recipients_outcome(&back.card, &developer(), names(&["planner", "builder"]))
        .await
        .expect("reviewer off, builder on");
    assert_eq!(swap.added, ["builder"]);
    assert_eq!(swap.card.to, ["planner", "builder"]);
}

/// A declared default recipient taken off a card hears nothing more, even
/// though every line on the board goes to the defaults. The one removing
/// them is someone else, so only the removal keeps them off the line.
#[tokio::test]
async fn a_default_recipient_removed_from_a_card_is_not_sent_the_line() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let c = card(&s, "d", "backlog").await;
    let both = board
        .set_recipients(
            &now(&s, &c).await,
            &developer(),
            vec!["orchestrator".to_owned(), "planner".to_owned()],
        )
        .await
        .expect("added");
    assert_eq!(both.to, ["orchestrator", "planner"]);

    let without = board
        .set_recipients(&both, &developer(), vec!["planner".to_owned()])
        .await
        .expect("removed");
    assert_eq!(without.to, ["planner"]);
    let said = lines(&s, &c).await;
    assert_eq!(said[1].body, "Removed orchestrator.");
    assert!(
        !said[1].to.iter().any(|n| n == "orchestrator"),
        "the removed default hears nothing more: {:?}",
        said[1].to
    );

    // Nor any later line the person's change sends to the defaults: the
    // card's own list wins for it.
    board
        .pin(&without, &developer(), true)
        .await
        .expect("pinned");
    let said = lines(&s, &c).await;
    assert_eq!(said[2].body, "Pinned to the top.");
    assert!(
        !said[2].to.iter().any(|n| n == "orchestrator"),
        "a later line skips the removed default: {:?}",
        said[2].to
    );
    // Another card's line still goes to it.
    let other = card(&s, "d2", "backlog").await;
    board
        .pin(&now(&s, &other).await, &developer(), true)
        .await
        .expect("pinned");
    assert_eq!(lines(&s, &other).await[0].to, ["orchestrator"]);
}

/// Every default a card took off is left out of its later lines, two taken
/// off in two changes alike; one added back hears them again.
#[tokio::test]
async fn each_default_taken_off_stays_off_until_added_back() {
    let s = stores().await;
    s.settings
        .board_recipients_set(&BoardRecipients {
            default: vec![
                "orchestrator".to_owned(),
                "planner".to_owned(),
                "reviewer".to_owned(),
            ],
        })
        .await
        .expect("recipients");
    let board = Board::new(&s.work, &s.settings);
    let c = card(&s, "two", "backlog").await;
    let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut at = board
        .set_recipients(
            &now(&s, &c).await,
            &developer(),
            names(&["orchestrator", "planner", "reviewer"]),
        )
        .await
        .expect("all three");
    at = board
        .set_recipients(&at, &developer(), names(&["planner", "reviewer"]))
        .await
        .expect("orchestrator off");
    at = board
        .set_recipients(&at, &developer(), names(&["reviewer"]))
        .await
        .expect("planner off");
    at = board.pin(&at, &developer(), true).await.expect("pinned");
    assert_eq!(lines(&s, &c).await.last().expect("line").to, ["reviewer"]);
    at = board
        .set_recipients(&at, &developer(), names(&["reviewer", "orchestrator"]))
        .await
        .expect("orchestrator back");
    board.pin(&at, &developer(), false).await.expect("unpinned");
    assert_eq!(
        lines(&s, &c).await.last().expect("line").to,
        ["orchestrator", "reviewer"],
        "added back, it hears the card again; planner still does not"
    );
}

/// Inside a column whose cards are the person's alone, none of the person's
/// changes sends a line: a reorder, an archive and a restore, an edit and a
/// style. The same changes on a card in an open column go to the defaults.
#[tokio::test]
async fn the_persons_changes_inside_a_private_column_reach_no_one() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    for (key, column, to) in [
        ("p", "drafts", Vec::<&str>::new()),
        ("o", "backlog", vec!["orchestrator"]),
    ] {
        // The person's own card: only its maker edits its text.
        let c = card_by(&s, key, column, developer()).await;
        // Made after it, the other card is on top: moving it up reorders.
        card(&s, &format!("{key}-beside"), column).await;
        board
            .place(&now(&s, &c).await, &developer(), column, Some(0))
            .await
            .expect("reorder");
        board
            .archive(&now(&s, &c).await, &developer(), true)
            .await
            .expect("archive");
        board
            .archive(&now(&s, &c).await, &developer(), false)
            .await
            .expect("restore");
        board
            .edit(
                &now(&s, &c).await,
                &developer(),
                Some(format!("Card {key}, renamed")),
                None,
                &limits,
            )
            .await
            .expect("edit");
        board
            .style(
                &now(&s, &c).await,
                &developer(),
                Some(Some("question".to_owned())),
                Some(Some("teal".to_owned())),
            )
            .await
            .expect("style");
        let said = lines(&s, &c).await;
        assert_eq!(said.len(), 5, "{key}: {said:?}");
        for line in said {
            assert_eq!(line.to, to, "{key}: {}", line.body);
        }
    }
}

fn librarian() -> Author {
    Author::new("librarian").expect("author")
}

/// Without an orch record, only the maker and named editors may edit.
#[tokio::test]
async fn an_agent_without_an_orch_record_needs_to_be_named_to_edit_anothers_text() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let almanac = card(&s, "almanac-x", "ready").await;
    // Before the card names an editor, the librarian is refused as anyone is.
    let refused = board
        .edit(
            &now(&s, &almanac).await,
            &librarian(),
            None,
            Some("Boundary, rewritten".to_owned()),
            &limits,
        )
        .await
        .expect_err("named by no one yet");
    assert!(
        matches!(&refused, BoardControlError::NotTheAuthor { maker, editors, .. }
            if maker == "orchestrator" && editors.is_empty()),
        "{refused:?}"
    );
    let named = board
        .set_editors(
            &now(&s, &almanac).await,
            &agent(),
            vec!["librarian".to_owned()],
        )
        .await
        .expect("the author names its editor");
    assert_eq!(named.editors, ["librarian"]);
    let line = lines(&s, &almanac).await.pop().expect("the naming's line");
    assert_eq!(
        line.change,
        Some(BoardChange::Editors {
            added: vec!["librarian".to_owned()],
            removed: Vec::new(),
        })
    );
    assert!(line.to.is_empty(), "an agent's change reaches no one");
    assert_eq!(
        line.change.as_ref().map(BoardChange::action),
        Some("editors"),
        "the line's word for the change, as every reader acts on it"
    );
    assert_eq!(line.body, "librarian may edit it now.");
    let edited = board
        .edit(
            &now(&s, &almanac).await,
            &librarian(),
            None,
            Some("Boundary, rewritten by the librarian".to_owned()),
            &limits,
        )
        .await
        .expect("the named editor edits");
    assert_eq!(edited.body, "Boundary, rewritten by the librarian");
    let by_author = board
        .edit(
            &now(&s, &almanac).await,
            &agent(),
            Some("Almanac x".to_owned()),
            None,
            &limits,
        )
        .await
        .expect("the author still edits");
    assert_eq!(by_author.title.as_deref(), Some("Almanac x"));
    let before = s.work.high_water().await.expect("mark before");
    let refused = board
        .edit(
            &now(&s, &almanac).await,
            &Author::new("builder").expect("author"),
            Some("Taken over".to_owned()),
            None,
            &limits,
        )
        .await
        .expect_err("another agent, named nowhere");
    assert!(
        matches!(&refused, BoardControlError::NotTheAuthor { maker, editors, .. }
            if maker == "orchestrator" && *editors == ["librarian"]),
        "{refused:?}"
    );
    assert!(
        refused.to_string().contains(
            "Only orchestrator, who made this card, or librarian, whom it names to edit it, can change its title or text"
        ),
        "{refused}"
    );
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
}

/// Nobody but the person edits the person's own cards: an agent is refused,
/// and the person's card names no editor, so none can be named on it.
#[tokio::test]
async fn nobody_but_the_person_edits_the_persons_card() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let persons = card_by(&s, "his", "ready", developer()).await;
    let before = s.work.high_water().await.expect("mark before");
    let refused = board
        .edit(
            &now(&s, &persons).await,
            &librarian(),
            Some("Taken over".to_owned()),
            None,
            &limits,
        )
        .await
        .expect_err("never the person's words");
    assert!(
        matches!(&refused, BoardControlError::NotTheAuthor { maker, editors, .. }
            if maker == hylla_work::DEVELOPER && editors.is_empty()),
        "{refused:?}"
    );
    let naming = board
        .set_editors(
            &now(&s, &persons).await,
            &developer(),
            vec!["librarian".to_owned()],
        )
        .await
        .expect_err("the person's card names no editor");
    assert!(
        matches!(&naming, BoardControlError::EditorsRefused { .. }),
        "{naming:?}"
    );
    assert!(
        naming
            .to_string()
            .contains("Nobody but the person edits the person's own cards"),
        "{naming}"
    );
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
    assert!(now(&s, &persons).await.editors.is_empty());
    let mine = board
        .edit(
            &now(&s, &persons).await,
            &developer(),
            Some("Still his".to_owned()),
            None,
            &limits,
        )
        .await
        .expect("the person edits his own");
    assert_eq!(mine.title.as_deref(), Some("Still his"));
}

/// The person's card stays the person's alone even where a row names an
/// editor on it, as no write path does but a stored row could; and the
/// person named on an agent's card is no editor of it either.
#[tokio::test]
async fn an_editor_a_row_names_on_the_persons_card_still_cannot_edit_it() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let declared = board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let named = |by: Author, who: &str| ChangeLine {
        author: by,
        body: format!("{who} may edit it now."),
        change: BoardChange::Editors {
            added: vec![who.to_owned()],
            removed: Vec::new(),
        },
        to: Vec::new(),
    };
    let persons = card_by(&s, "his-named", "ready", developer()).await;
    let persons = s
        .work
        .change_card(
            &now(&s, &persons).await,
            CardChange {
                editors: Some(vec!["librarian".to_owned()]),
                ..CardChange::default()
            },
            Vec::new(),
            named(developer(), "librarian"),
            &declared,
        )
        .await
        .expect("a row naming an editor");
    assert_eq!(persons.editors, ["librarian"]);
    let theirs = card(&s, "agents-named", "ready").await;
    let theirs = s
        .work
        .change_card(
            &now(&s, &theirs).await,
            CardChange {
                editors: Some(vec![hylla_work::DEVELOPER.to_owned()]),
                ..CardChange::default()
            },
            Vec::new(),
            named(agent(), hylla_work::DEVELOPER),
            &declared,
        )
        .await
        .expect("a row naming the person");
    assert_eq!(theirs.editors, [hylla_work::DEVELOPER]);
    let before = s.work.high_water().await.expect("mark before");
    let mut refused = Vec::new();
    for (on, by) in [(&persons, librarian()), (&theirs, developer())] {
        let edited = board
            .edit(
                &now(&s, on).await,
                &by,
                Some("Taken over".to_owned()),
                None,
                &limits,
            )
            .await;
        refused.push((
            by.as_str().to_owned(),
            matches!(edited, Err(BoardControlError::NotTheAuthor { .. })),
        ));
    }
    assert_eq!(
        refused,
        [
            ("librarian".to_owned(), true),
            (hylla_work::DEVELOPER.to_owned(), true)
        ],
        "each refused as not the author"
    );
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
}

/// Only the author names a card's editors: an editor naming another, or
/// taking itself or another off, is refused; so is anyone else, and nothing
/// is written. The author takes an editor off, and the editor is refused
/// after.
#[tokio::test]
async fn an_editor_cannot_name_further_editors() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let almanac = card(&s, "almanac-y", "ready").await;
    board
        .set_editors(
            &now(&s, &almanac).await,
            &agent(),
            vec!["librarian".to_owned()],
        )
        .await
        .expect("named by its author");
    let before = s.work.high_water().await.expect("mark before");
    for (by, editors) in [
        (
            librarian(),
            vec!["librarian".to_owned(), "builder".to_owned()],
        ),
        (librarian(), Vec::new()),
        (
            Author::new("builder").expect("author"),
            vec!["builder".to_owned()],
        ),
    ] {
        let refused = board
            .set_editors(&now(&s, &almanac).await, &by, editors)
            .await
            .expect_err("only the author names editors");
        assert!(
            matches!(&refused, BoardControlError::EditorsRefused { .. }),
            "{}: {refused:?}",
            by.as_str()
        );
        assert!(
            refused
                .to_string()
                .contains("Only orchestrator, who made this card, names who may edit it"),
            "{refused}"
        );
    }
    assert_eq!(s.work.high_water().await.expect("mark after"), before);
    assert_eq!(now(&s, &almanac).await.editors, ["librarian"]);
    // The author names neither itself nor the person.
    for name in ["orchestrator", hylla_work::DEVELOPER] {
        let refused = board
            .set_editors(&now(&s, &almanac).await, &agent(), vec![name.to_owned()])
            .await
            .expect_err("no editor that is the author or the person");
        assert!(
            matches!(&refused, BoardControlError::EditorsRefused { .. }),
            "{name}: {refused:?}"
        );
    }
    board
        .set_editors(&now(&s, &almanac).await, &agent(), Vec::new())
        .await
        .expect("the author takes its editor off");
    let line = lines(&s, &almanac).await.pop().expect("the removal's line");
    assert_eq!(line.body, "librarian may no longer edit it.");
    let refused = board
        .edit(
            &now(&s, &almanac).await,
            &librarian(),
            None,
            Some("After".to_owned()),
            &limits,
        )
        .await
        .expect_err("no longer named");
    assert!(
        matches!(refused, BoardControlError::NotTheAuthor { .. }),
        "{refused:?}"
    );
}

/// A draft sent to the people picked goes to them and no one else, after
/// the send too: the person's next move of that card reaches no board
/// default the person never picked for it.
#[tokio::test]
async fn a_sent_draft_never_reaches_a_default_the_person_did_not_pick() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card_by(&s, "picked-only", "drafts", developer()).await;
    board
        .set_recipients(&now(&s, &a).await, &developer(), vec!["planner".to_owned()])
        .await
        .expect("pick planner");
    board
        .place(&now(&s, &a).await, &developer(), "ready", None)
        .await
        .expect("sent");
    board
        .place(&now(&s, &a).await, &developer(), "done", None)
        .await
        .expect("moved on");
    let last = lines(&s, &a).await.pop().expect("the second move");
    assert!(
        !last.to.iter().any(|n| n == "orchestrator"),
        "the board default nobody picked hears the sent draft: {:?}",
        last.to
    );
    assert_eq!(last.to, ["planner"], "the one picked still hears it");
}

/// Only leaving a private column sends a card. A move between open columns sends
/// nothing, so the card's later lines still go to the defaults, not to the one it names.
#[tokio::test]
async fn a_move_between_open_columns_sends_no_card_so_later_lines_reach_the_defaults() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let c = card_by(&s, "moved-open", "backlog", developer()).await;
    board
        .set_recipients(&now(&s, &c).await, &developer(), vec!["planner".to_owned()])
        .await
        .expect("pick planner");
    board
        .place(&now(&s, &c).await, &developer(), "ready", None)
        .await
        .expect("moved between open columns");
    assert!(
        lines(&s, &c).await.iter().any(|line| matches!(
            line.change,
            Some(BoardChange::Moved {
                revealed: false,
                ..
            })
        )),
        "the fixture moved it and did not send it"
    );
    board
        .pin(&now(&s, &c).await, &developer(), true)
        .await
        .expect("pinned");
    let said = lines(&s, &c).await;
    let pinned = said
        .iter()
        .find(|line| line.change == Some(BoardChange::Pinned))
        .expect("the pin line");
    assert_eq!(
        pinned.to,
        ["orchestrator"],
        "a later line still reaches the defaults"
    );
}

/// What a card took off is judged by the card at HEAD, so a caller holding a copy read
/// before the name was added back still hears that it is not off.
#[tokio::test]
async fn taken_off_reads_the_card_at_head_not_the_copy_it_is_given() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let c = card_by(&s, "stale-off", "backlog", developer()).await;
    let both = board
        .set_recipients(
            &now(&s, &c).await,
            &developer(),
            vec!["orchestrator".to_owned(), "planner".to_owned()],
        )
        .await
        .expect("both");
    let copy = board
        .set_recipients(&both, &developer(), vec!["planner".to_owned()])
        .await
        .expect("orchestrator off");
    let names = s.settings.board_names().await.expect("names");
    assert_eq!(
        s.work.taken_off(&copy, &names).await.expect("off"),
        ["orchestrator"],
        "the copy is current, and the name is off"
    );
    board
        .set_recipients(
            &copy,
            &developer(),
            vec!["planner".to_owned(), "orchestrator".to_owned()],
        )
        .await
        .expect("orchestrator back");
    assert_eq!(
        now(&s, &c).await.to,
        ["planner", "orchestrator"],
        "the card holds the name again"
    );
    assert!(
        s.work
            .taken_off(&copy, &names)
            .await
            .expect("off")
            .is_empty(),
        "added back since the copy was read"
    );
}

/// The list says who is off, not how often: a name taken off twice is on it once.
#[tokio::test]
async fn taken_off_names_a_name_removed_twice_once() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let c = card_by(&s, "off-twice", "backlog", developer()).await;
    for to in [
        vec!["orchestrator", "planner"],
        vec!["planner"],
        vec!["planner", "orchestrator"],
        vec!["planner"],
    ] {
        board
            .set_recipients(
                &now(&s, &c).await,
                &developer(),
                to.into_iter().map(str::to_owned).collect(),
            )
            .await
            .expect("recipients");
    }
    let removals = lines(&s, &c)
        .await
        .iter()
        .filter(|line| {
            matches!(
                &line.change,
                Some(BoardChange::Recipients { removed, .. })
                    if removed.iter().any(|name| name == "orchestrator")
            )
        })
        .count();
    assert_eq!(removals, 2, "the fixture removed the name twice");
    let names = s.settings.board_names().await.expect("names");
    assert_eq!(
        s.work
            .taken_off(&now(&s, &c).await, &names)
            .await
            .expect("off"),
        ["orchestrator"],
        "once each"
    );
}

/// The line adding `builder` back to a card that went to it and that it received, once
/// the card sits in `column`.
async fn line_adding_back_one_who_received(s: &Stores, key: &str, column: &str) -> WorkNode {
    let board = Board::new(&s.work, &s.settings);
    let c = card_by(s, key, "backlog", developer()).await;
    board
        .set_recipients(
            &now(s, &c).await,
            &developer(),
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("both");
    s.work
        .record_receipt(
            &c.id,
            &Author::new("builder").expect("author"),
            hylla_work::ReceiptStage::Received,
        )
        .await
        .expect("receipt");
    board
        .set_recipients(&now(s, &c).await, &developer(), vec!["planner".to_owned()])
        .await
        .expect("builder off");
    board
        .place(&now(s, &c).await, &developer(), column, None)
        .await
        .expect("into its column");
    board
        .set_recipients(
            &now(s, &c).await,
            &developer(),
            vec!["planner".to_owned(), "builder".to_owned()],
        )
        .await
        .expect("builder back");
    let added_back = Some(BoardChange::Recipients {
        added: vec!["builder".to_owned()],
        removed: Vec::new(),
    });
    lines(s, &c)
        .await
        .into_iter()
        .find(|line| line.change == added_back)
        .expect("the line adding builder back")
}

/// A marked line reaches no one, even a name that already received the card: telling
/// them would say who the person added while the card was theirs alone. On an open card
/// the same change tells them, so this cannot pass by the receipt going unread.
#[tokio::test]
async fn a_private_recipients_line_reaches_no_one_who_received_the_card() {
    let s = stores().await;
    let open = line_adding_back_one_who_received(&s, "back-open", "ready").await;
    assert!(open.to.iter().any(|n| n == "builder"), "{:?}", open.to);
    let shut = line_adding_back_one_who_received(&s, "back-shut", "drafts").await;
    assert_eq!(
        shut.body,
        hylla_work::PRIVATE_RECIPIENTS_WORDS,
        "the fixture"
    );
    assert!(
        shut.to.is_empty(),
        "a private line reaches no one: {:?}",
        shut.to
    );
}
