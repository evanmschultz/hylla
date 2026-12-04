//! What one phone board check and one card open read from `work.db`, on a
//! board with several closed versions behind every card. A check after a
//! write must read what that write changed, never the whole graph or every
//! card's history again: a phone and every open window check about once a
//! second while agents write. Bounds are on rows read, never on time; the
//! times print as data only.

use std::collections::BTreeMap;

use super::*;
use futures::TryStreamExt;
use hylla_model::SnapshotPredicate;

use crate::board_sync::kanban_board_since;
use crate::dto::{KanbanBoardChanges, KanbanBoardSinceRequest};
use crate::work_board::{kanban_board_mark, kanban_card, kanban_card_now};

/// Each history round moves every live free card one column on and edits its
/// text, so after three a card is back in its first column with six more
/// closed versions behind it, the way a card on a long-used board carries
/// history.
const HISTORY_ROUNDS: usize = 3;
const ROUNDS: usize = 9;
const COLUMNS: [&str; 3] = ["todo", "doing", "done"];

/// Payload rows a check reads after one write of each kind, and a card open
/// reads, at every board size this measures: today's cost, as a ratchet. A
/// count that grows fails; one that falls fails until its budget is lowered.
/// `crates/hylla-work/tests/it/board_size_budget.rs` holds the other hot reads.
const CHECK_ROWS_AFTER_A_COMMENT: u64 = 2;
const CHECK_ROWS_AFTER_A_MOVE: u64 = 6;
const CARD_OPEN_ROWS: u64 = 0;

/// The board behind the counting spy, with the store itself kept so the rows
/// its reads decode can be counted. The spy does not pass the work schema
/// call on, so the store is given its work indexes here, as the app's own
/// open gives them.
async fn counted_store(dir: &std::path::Path) -> (WorkGraph, Arc<CallCount>, Arc<SqliteStorage>) {
    let store = Arc::new(
        SqliteStorage::open_local_as(dir.join("work.db"), hylla_storage_sqlite::StoreRole::Work)
            .await
            .expect("work.db"),
    );
    Storage::ensure_schema(store.as_ref())
        .await
        .expect("schema");
    store
        .ensure_work_receipt_schema()
        .await
        .expect("work indexes");
    let spy = Arc::new(CallCount::new(store.clone()));
    let work = WorkGraph::from_storage(spy.clone()).await.expect("schema");
    (work, spy, store)
}

/// The ask a reader holding `copy` sends next, as `askOf` in
/// `app/src/lib/boardSync.ts` builds it.
fn ask_of(copy: &KanbanBoardChanges) -> KanbanBoardSinceRequest {
    KanbanBoardSinceRequest {
        since: copy.at,
        store_id: Some(copy.store_id.clone()),
        held: copy.held.clone(),
    }
}

fn work_scope() -> Scope {
    Scope::Artifact(
        ArtifactRef::new(super::super::WORK_ARTIFACT_ID, super::super::WORK_BRANCH).unwrap(),
    )
}

async fn count_nodes(
    store: &SqliteStorage,
    kinds: &[WorkNodeKind],
    snapshot: Option<SnapshotPredicate>,
) -> usize {
    Storage::nodes(
        store,
        NodeQuery {
            scope: Some(work_scope()),
            kinds: kinds.iter().map(|kind| kind.as_str().into()).collect(),
            snapshot,
            ..NodeQuery::default()
        },
    )
    .try_fold(0usize, |n, _| async move { Ok(n + 1) })
    .await
    .unwrap()
}

/// `(open nodes, node versions, edge versions, open comments)` at `at`.
async fn fixture_size(store: &SqliteStorage, at: Snapshot) -> (usize, usize, usize, usize) {
    let open = count_nodes(store, &[], None).await;
    let versions = count_nodes(store, &[], Some(SnapshotPredicate::AtOrBefore(at))).await;
    let comments = count_nodes(store, &[WorkNodeKind::Comment], None).await;
    let edges = Storage::edges(
        store,
        EdgeQuery {
            scope: Some(work_scope()),
            snapshot: Some(SnapshotPredicate::AtOrBefore(at)),
            ..EdgeQuery::default()
        },
    )
    .try_fold(0usize, |n, _| async move { Ok(n + 1) })
    .await
    .unwrap();
    (open, versions, edges, comments)
}

/// Node rows a write opened or closed after `since`: what any reader that
/// last looked at `since` must at least learn.
async fn changed_rows(store: &SqliteStorage, since: Snapshot) -> usize {
    count_nodes(store, &[], Some(SnapshotPredicate::After(since))).await
        + count_nodes(store, &[], Some(SnapshotPredicate::ClosedAfter(since))).await
}

/// One measured call: time, storage calls, of which drains, whole-graph
/// scans, payload rows.
#[derive(Debug, Clone, Copy)]
struct Cost {
    ms: f64,
    calls: usize,
    drains: usize,
    scans: usize,
    rows: u64,
}

async fn cost<T, Fut: std::future::Future<Output = T>>(
    spy: &CallCount,
    store: &SqliteStorage,
    call: Fut,
) -> (T, Cost) {
    spy.take();
    spy.take_scans();
    let rows = store.reader_payload_row_count();
    let start = Instant::now();
    let out = call.await;
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let (calls, drains) = spy.take();
    let scans = spy.take_scans();
    let rows = store.reader_payload_row_count() - rows;
    (
        out,
        Cost {
            ms,
            calls,
            drains,
            scans,
            rows,
        },
    )
}

fn report(name: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    eprintln!(
        "PHONE_CHECK {name} median={:.3} min={:.3} max={:.3} samples={}",
        samples[samples.len() / 2],
        samples[0],
        samples[samples.len() - 1],
        samples.len()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_board_check_and_a_card_open_read_only_what_changed() {
    phone_check(500).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement at a long-lived board's size: run with --ignored --nocapture"]
async fn a_board_check_and_a_card_open_read_only_what_changed_at_4100_cards() {
    phone_check(4100).await;
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: seed, age, then check round by round"
)]
async fn phone_check(free_cards: usize) {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy, store) = counted_store(dir.path()).await;
    let settings = seeded_settings().await;
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut c = hylla_config::Cascade::new();
        c.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        c
    })
    .unwrap();
    let cols = hylla_work::DeclaredColumns::new(COLUMNS).unwrap();
    let person = author("developer");

    let start = Instant::now();
    let seeded = seed_board(&work, free_cards, dir.path()).await;
    let seed_s = start.elapsed().as_secs_f64();

    let start = Instant::now();
    let live: Vec<NodeId> = {
        let head = work.head().await.unwrap();
        head.ids_of(WorkNodeKind::Card)
            .into_iter()
            .filter(|id| {
                let card = head.node(id).unwrap();
                card.title.is_some() && !card.archived
            })
            .collect()
    };
    let board = hylla_work::Board::new(&work, &settings);
    for round in 0..HISTORY_ROUNDS {
        for id in &live {
            let card = work.node(id).await.unwrap();
            let now = card.column.as_deref().expect("a free card has a column");
            let at = COLUMNS.iter().position(|c| *c == now).unwrap();
            let card = work
                .move_card(
                    &card,
                    author("orchestrator"),
                    COLUMNS[(at + 1) % COLUMNS.len()],
                    &cols,
                )
                .await
                .unwrap();
            let maker = work.maker(id).await.unwrap();
            board
                .edit(
                    &card,
                    &maker,
                    None,
                    Some(format!("Edited text, history round {round}.\nSecond line.")),
                    &limits,
                )
                .await
                .unwrap();
        }
    }
    let history_s = start.elapsed().as_secs_f64();
    let at = work.high_water().await.unwrap();
    let (open_nodes, node_versions, edge_versions, comments) = fixture_size(&store, at).await;
    eprintln!(
        "PHONE_CHECK fixture free_cards={} run_cards={} seeded_thread_nodes={} history_rounds={HISTORY_ROUNDS} \
         live_cards_rewritten={} open_nodes={open_nodes} node_versions={node_versions} \
         edge_versions={edge_versions} open_comments={comments} head_write={} seed_s={seed_s:.1} history_s={history_s:.1}",
        seeded.free_cards,
        seeded.run_cards,
        seeded.thread_nodes,
        live.len(),
        at.value(),
    );

    let (whole, whole_cost) = cost(
        &spy,
        &store,
        kanban_board_since(
            &work,
            &settings,
            None,
            Some(&person),
            &KanbanBoardSinceRequest::default(),
        ),
    )
    .await;
    let whole = whole.unwrap();
    let whole_bytes = serde_json::to_vec(&whole).unwrap().len();
    assert_eq!(whole.since, 0, "the first ask is answered whole");
    assert!(!whole.free_cards.is_empty(), "the whole board holds cards");
    eprintln!(
        "PHONE_CHECK whole_since ms={:.3} bytes={whole_bytes} calls={} drains={} scans={} payload_rows={} free_cards={} run_cards={}",
        whole_cost.ms,
        whole_cost.calls,
        whole_cost.drains,
        whole_cost.scans,
        whole_cost.rows,
        whole.free_cards.len(),
        whole.cards.len(),
    );
    let mut ask = ask_of(&whole);
    let mut last_mark = kanban_board_mark(&work, &settings, None)
        .await
        .unwrap()
        .mark;

    let id = |key: &str| work.id_for(WorkNodeKind::Card, key).unwrap();
    // Two comments, a question with a follow-up, and an outcome: a thread.
    let opened = id("card-10");
    let commented = id("card-6");
    let mut samples: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut push = |name: &'static str, value: f64| samples.entry(name).or_default().push(value);
    for round in 0..ROUNDS {
        let before = Snapshot::committed(ask.since).unwrap();
        let start = Instant::now();
        let (written, kind) = if round % 2 == 0 {
            work.create(
                node(
                    WorkNodeKind::Comment,
                    &format!("measure-c-{round}"),
                    "A comment the phone check must carry.",
                ),
                &[(WorkEdgeKind::On, commented.clone())],
            )
            .await
            .unwrap();
            (commented.clone(), "comment")
        } else {
            // A card still in `todo`: the history rounds bring each back.
            let moved = id(&format!("card-{}", 3 + 6 * round));
            let card = work.node(&moved).await.unwrap();
            assert_eq!(card.column.as_deref(), Some("todo"));
            work.move_card(&card, author("developer"), "done", &cols)
                .await
                .unwrap();
            (moved, "move")
        };
        let write_ms = start.elapsed().as_secs_f64() * 1000.0;

        // What this round may read, measured outside every counted window.
        let now = work.high_water().await.unwrap();
        let w = changed_rows(&store, before).await;
        let t = work
            .card_thread_head_at(&written, now)
            .await
            .unwrap()
            .rows_read();
        let t_open = work
            .card_thread_head_at(&opened, now)
            .await
            .unwrap()
            .rows_read();

        let (mark, mark_cost) = cost(&spy, &store, kanban_board_mark(&work, &settings, None)).await;
        let mark = mark.unwrap().mark;
        assert_ne!(mark, last_mark, "round {round}: the write moves the mark");

        let (reply, since_cost) = cost(
            &spy,
            &store,
            kanban_board_since(&work, &settings, None, Some(&person), &ask),
        )
        .await;
        let reply = reply.unwrap();
        let since_bytes = serde_json::to_vec(&reply).unwrap().len();
        assert_ne!(reply.since, 0, "round {round}: answered as changes");
        let carried = reply
            .free_cards
            .iter()
            .find(|c| c.id == written.as_str())
            .unwrap_or_else(|| panic!("round {round}: the {kind} is in the changes"));
        if kind == "move" {
            assert_eq!(carried.column, "done", "round {round}: the move is seen");
        }
        ask = ask_of(&reply);

        let (quiet, quiet_cost) =
            cost(&spy, &store, kanban_board_mark(&work, &settings, None)).await;
        assert_eq!(quiet.unwrap().mark, mark, "no write, no move");
        last_mark = mark;

        let (again, again_cost) = cost(
            &spy,
            &store,
            kanban_board_since(&work, &settings, None, Some(&person), &ask),
        )
        .await;
        let again = again.unwrap();
        assert!(
            again.free_cards.is_empty() && again.cards.is_empty(),
            "round {round}: a check with nothing new carries no card"
        );

        let (read, card_cost) = cost(&spy, &store, kanban_card(&work, opened.as_str())).await;
        let read = read.unwrap();
        let card_bytes = serde_json::to_vec(&read).unwrap().len();
        let card = read.free_card.expect("the opened card reads");
        assert!(
            card.thread_held && !card.comments.is_empty(),
            "the opened card carries its thread"
        );
        let (read_now, card_now_cost) = cost(
            &spy,
            &store,
            kanban_card_now(&work, &settings, opened.as_str()),
        )
        .await;
        assert!(
            read_now.unwrap().free_card.is_some(),
            "the opened card reads now"
        );

        eprintln!(
            "PHONE_CHECK round={round} write={kind} write_ms={write_ms:.3} w={w} t={t} t_open={t_open} mark_ms={:.3} since_ms={:.3} \
             since_bytes={since_bytes} since_free_cards={} since_calls={} since_drains={} since_scans={} since_payload_rows={} \
             quiet_mark_ms={:.3} quiet_since_ms={:.3} quiet_since_rows={} card_ms={:.3} card_bytes={card_bytes} card_calls={} \
             card_scans={} card_payload_rows={} card_now_ms={:.3} card_now_scans={} card_now_payload_rows={}",
            mark_cost.ms,
            since_cost.ms,
            reply.free_cards.len(),
            since_cost.calls,
            since_cost.drains,
            since_cost.scans,
            since_cost.rows,
            quiet_cost.ms,
            again_cost.ms,
            again_cost.rows,
            card_cost.ms,
            card_cost.calls,
            card_cost.scans,
            card_cost.rows,
            card_now_cost.ms,
            card_now_cost.scans,
            card_now_cost.rows,
        );
        let bound = u64::try_from(2 * w + t + 8).unwrap();
        assert!(
            since_cost.rows <= bound,
            "round {round}: a check after one {kind} read {} rows; what changed allows {bound}",
            since_cost.rows
        );
        assert_eq!(
            again_cost.rows, 0,
            "round {round}: a check at the same write reads no row"
        );
        let budget = if kind == "move" {
            CHECK_ROWS_AFTER_A_MOVE
        } else {
            CHECK_ROWS_AFTER_A_COMMENT
        };
        assert_eq!(
            since_cost.rows, budget,
            "round {round}: a check after one {kind} read {} rows against a budget of {budget}; \
             a lower count lowers the budget",
            since_cost.rows
        );
        for (what, rows) in [
            ("card open", card_cost.rows),
            ("card open now", card_now_cost.rows),
        ] {
            assert_eq!(
                rows, CARD_OPEN_ROWS,
                "round {round}: a {what} read {rows} rows against a budget of {CARD_OPEN_ROWS}"
            );
        }
        let open_bound = u64::try_from(t_open + 2).unwrap();
        assert!(
            card_cost.rows <= open_bound,
            "round {round}: a card open read {} rows; its thread is {t_open}",
            card_cost.rows
        );
        assert!(
            card_now_cost.rows <= open_bound,
            "round {round}: a card open as the person reads it read {} rows; its thread is {t_open}",
            card_now_cost.rows
        );
        for (what, scans) in [
            ("check", since_cost.scans),
            ("quiet check", again_cost.scans),
            ("card open", card_cost.scans),
            ("card open now", card_now_cost.scans),
        ] {
            assert_eq!(
                scans, 0,
                "round {round}: a {what} reads no whole graph and no whole history"
            );
        }
        push("write_ms", write_ms);
        push("mark_ms", mark_cost.ms);
        push("since_ms", since_cost.ms);
        push("since_bytes", since_bytes as f64);
        push("since_calls", since_cost.calls as f64);
        push("since_payload_rows", since_cost.rows as f64);
        push("quiet_since_ms", again_cost.ms);
        push("card_ms", card_cost.ms);
        push("card_now_ms", card_now_cost.ms);
        push("card_bytes", card_bytes as f64);
        push("card_payload_rows", card_cost.rows as f64);
    }
    for (name, values) in samples {
        report(name, values);
    }
}

/// Payload rows resolving one write's links reads: the cards and entries they
/// name, the card written on, and no other card's rows, at every board size.
/// Card speed-3-card-scoped-reads-2026-11-12.
const LINK_RESOLVE_ROWS: u64 = 8;

/// A comment's links to a card, a comment, an answer, a run's step card and a
/// card that is not there resolve by reading those alone, so a write costs the
/// same beside 100 cards as beside 500.
#[tokio::test(flavor = "multi_thread")]
async fn resolving_a_writes_links_reads_only_what_they_name() {
    use crate::dto::{LinkRequest, LinkRequestTarget};

    let mut measured = Vec::new();
    for free in [100, 500] {
        let dir = tempfile::tempdir().unwrap();
        let (work, spy, store) = counted_store(dir.path()).await;
        let settings = seeded_settings().await;
        seed_board(&work, free, dir.path()).await;
        let card = |key: &str| work.id_for(WorkNodeKind::Card, key).unwrap();
        let answer = work
            .answer_id_of(&work.id_for(WorkNodeKind::Question, "q-12").unwrap())
            .await
            .unwrap();
        let link = |key: &str, target: LinkRequestTarget| LinkRequest {
            key: key.to_owned(),
            target,
        };
        let links = vec![
            link(
                "card",
                LinkRequestTarget::Card {
                    id: card("card-10").to_string(),
                    title: None,
                },
            ),
            link(
                "comment",
                LinkRequestTarget::Comment {
                    id: work
                        .id_for(WorkNodeKind::Comment, "c-11-0")
                        .unwrap()
                        .to_string(),
                },
            ),
            link(
                "answer",
                LinkRequestTarget::Comment {
                    id: answer.to_string(),
                },
            ),
            link(
                "step",
                LinkRequestTarget::Card {
                    id: card("run%2F0:step%3A1").to_string(),
                    title: None,
                },
            ),
            link(
                "gone",
                LinkRequestTarget::Card {
                    id: card("no-such-card").to_string(),
                    title: None,
                },
            ),
        ];
        let on = card("card-6");
        let (resolved, cost) = cost(
            &spy,
            &store,
            crate::card_write::item_links(&work, &settings, Some(&on), links),
        )
        .await;
        let (resolved, copies) = resolved.unwrap();
        assert!(copies.is_empty(), "no file was linked");
        assert_eq!(
            resolved
                .links
                .iter()
                .map(|l| l.key.as_str())
                .collect::<Vec<_>>(),
            ["card", "comment", "answer", "step", "gone"],
        );
        eprintln!(
            "LINK_RESOLVE free_cards={free} payload_rows={} calls={} scans={}",
            cost.rows, cost.calls, cost.scans
        );
        measured.push((free, cost.rows, cost.scans));
    }
    for &(free, rows, scans) in &measured {
        assert_eq!(
            rows, LINK_RESOLVE_ROWS,
            "beside {free} cards resolving the links read {rows} rows against a budget of \
             {LINK_RESOLVE_ROWS}; every size reads (cards, rows, whole-graph reads) {measured:?}"
        );
        assert_eq!(scans, 0, "beside {free} cards: no whole-graph read");
    }
}
