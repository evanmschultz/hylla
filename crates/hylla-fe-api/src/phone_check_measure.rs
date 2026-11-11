//! What one phone board check and one card open cost the desktop, on a board
//! the size a long-lived one reaches, with several closed versions behind
//! every card. The same file runs on several commits so their numbers compare.
//! It prints numbers and proves no speed; it asserts only that each reply
//! carries the write, so it cannot pass on an empty read.

use std::collections::BTreeMap;

use super::*;
use futures::TryStreamExt;
use hylla_model::SnapshotPredicate;

use crate::board_sync::kanban_board_since;
use crate::dto::{KanbanBoardChanges, KanbanBoardSinceRequest};
use crate::work_board::{kanban_board_mark, kanban_card};

const FREE_CARDS: usize = 4100;
/// Each round moves every live free card one column on and edits its text,
/// so after three a card is back in its first column with six more closed
/// versions behind it, the way a card on a long-used board carries history.
const HISTORY_ROUNDS: usize = 3;
const ROUNDS: usize = 9;
const COLUMNS: [&str; 3] = ["todo", "doing", "done"];

/// The board behind the counting spy, with the store itself kept so the rows
/// its reads decode can be counted.
async fn counted_store(dir: &std::path::Path) -> (WorkGraph, Arc<CallCount>, Arc<SqliteStorage>) {
    let store = Arc::new(
        SqliteStorage::open_local(dir.join("work.db"))
            .await
            .expect("work.db"),
    );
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

/// `(open nodes, node versions, edge versions, open comments)` at `at`.
async fn fixture_size(store: &SqliteStorage, at: Snapshot) -> (usize, usize, usize, usize) {
    let scope = Scope::Artifact(
        ArtifactRef::new(super::super::WORK_ARTIFACT_ID, super::super::WORK_BRANCH).unwrap(),
    );
    let count_nodes = |comments_only: bool, snapshot| {
        let kinds = if comments_only {
            vec![WorkNodeKind::Comment.as_str().into()]
        } else {
            Vec::new()
        };
        Storage::nodes(
            store,
            NodeQuery {
                scope: Some(scope.clone()),
                kinds,
                snapshot,
                ..NodeQuery::default()
            },
        )
        .try_fold(0usize, |n, _| async move { Ok(n + 1) })
    };
    let open = count_nodes(false, None).await.unwrap();
    let versions = count_nodes(false, Some(SnapshotPredicate::AtOrBefore(at)))
        .await
        .unwrap();
    let comments = count_nodes(true, None).await.unwrap();
    let edges = Storage::edges(
        store,
        EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::AtOrBefore(at)),
            ..EdgeQuery::default()
        },
    )
    .try_fold(0usize, |n, _| async move { Ok(n + 1) })
    .await
    .unwrap();
    (open, versions, edges, comments)
}

/// One measured call: time, storage calls, of which drains, payload rows.
#[derive(Debug, Clone, Copy)]
struct Cost {
    ms: f64,
    calls: usize,
    drains: usize,
    rows: u64,
}

async fn cost<T, Fut: std::future::Future<Output = T>>(
    spy: &CallCount,
    store: &SqliteStorage,
    call: Fut,
) -> (T, Cost) {
    spy.take();
    let rows = store.reader_payload_row_count();
    let start = Instant::now();
    let out = call.await;
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let (calls, drains) = spy.take();
    let rows = store.reader_payload_row_count() - rows;
    (
        out,
        Cost {
            ms,
            calls,
            drains,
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
#[ignore = "a measurement: seeds thousands of cards; run with --ignored --nocapture"]
async fn phone_check_and_card_open_on_a_large_board_with_history() {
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
    let seeded = seed_board(&work, FREE_CARDS, dir.path()).await;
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
    let at = work.head().await.unwrap().at();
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
        "PHONE_CHECK whole_since ms={:.3} bytes={whole_bytes} calls={} drains={} payload_rows={} free_cards={} run_cards={}",
        whole_cost.ms,
        whole_cost.calls,
        whole_cost.drains,
        whole_cost.rows,
        whole.free_cards.len(),
        whole.cards.len(),
    );
    let mut ask = ask_of(&whole);
    let mut last_mark = kanban_board_mark(&work, &settings).await.unwrap().mark;

    let id = |key: &str| work.id_for(WorkNodeKind::Card, key).unwrap();
    // Two comments, a question with a follow-up, and an outcome: a thread.
    let opened = id("card-10");
    let commented = id("card-6");
    let mut samples: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut push = |name: &'static str, value: f64| samples.entry(name).or_default().push(value);
    for round in 0..ROUNDS {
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

        let (mark, mark_cost) = cost(&spy, &store, kanban_board_mark(&work, &settings)).await;
        let mark = mark.unwrap().mark;
        assert_ne!(mark, last_mark, "round {round}: the write moves the mark");

        let (reply, since_cost) = cost(
            &spy,
            &store,
            kanban_board_since(&work, &settings, Some(&person), &ask),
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

        let (quiet, quiet_cost) = cost(&spy, &store, kanban_board_mark(&work, &settings)).await;
        assert_eq!(quiet.unwrap().mark, mark, "no write, no move");
        last_mark = mark;

        let (read, card_cost) = cost(&spy, &store, kanban_card(&work, opened.as_str())).await;
        let read = read.unwrap();
        let card_bytes = serde_json::to_vec(&read).unwrap().len();
        let card = read.free_card.expect("the opened card reads");
        assert!(
            card.thread_held && !card.comments.is_empty(),
            "the opened card carries its thread"
        );

        eprintln!(
            "PHONE_CHECK round={round} write={kind} write_ms={write_ms:.3} mark_ms={:.3} since_ms={:.3} \
             since_bytes={since_bytes} since_free_cards={} since_calls={} since_drains={} since_payload_rows={} \
             quiet_mark_ms={:.3} card_ms={:.3} card_bytes={card_bytes} card_calls={} card_payload_rows={}",
            mark_cost.ms,
            since_cost.ms,
            reply.free_cards.len(),
            since_cost.calls,
            since_cost.drains,
            since_cost.rows,
            quiet_cost.ms,
            card_cost.ms,
            card_cost.calls,
            card_cost.rows,
        );
        push("write_ms", write_ms);
        push("mark_ms", mark_cost.ms);
        push("mark_calls", mark_cost.calls as f64);
        push("mark_payload_rows", mark_cost.rows as f64);
        push("since_ms", since_cost.ms);
        push("since_bytes", since_bytes as f64);
        push("since_calls", since_cost.calls as f64);
        push("since_drains", since_cost.drains as f64);
        push("since_payload_rows", since_cost.rows as f64);
        push("quiet_mark_ms", quiet_cost.ms);
        push("quiet_mark_calls", quiet_cost.calls as f64);
        push("card_ms", card_cost.ms);
        push("card_bytes", card_bytes as f64);
        push("card_calls", card_cost.calls as f64);
        push("card_drains", card_cost.drains as f64);
        push("card_payload_rows", card_cost.rows as f64);
    }
    for (name, values) in samples {
        report(name, values);
    }
}
