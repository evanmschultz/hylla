//! What each board action leaves in `work.db`, and what each hot read reads from it,
//! held to budgets set at today's measured cost.
//!
//! The budgets are a ratchet. A cost above its budget fails, so no cost grows
//! unseen; a cost well below it fails too, asking for the budget to be lowered, so
//! each fix is held at the number it reached. Each failure prints the measured
//! budget as Rust, ready to paste.
//!
//! Writes go through the real calls on a board [`seed_in_bulk`] made, so each
//! carries its routes, its projections and its full-text rows as it does in the app.
//! Bytes come from `dbstat` after a full checkpoint, on a copy whose full-text index
//! is merged into one segment, so an action is charged for the index entries it
//! writes and never for a segment merge that happens to land in its batch. File
//! growth is the board's own file. Pages and file growth are the median of
//! [`BOARDS`] boards, as where random keys land moves them on any one board. Rows
//! come from counts.
//! Reads are counted in payload rows by the real adapter's reader.

use crate::seeded_board;

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::time::Instant;

use hylla_model::NodeId;
use hylla_test_support::board_format::BoardFormat;
use hylla_test_support::rows::open_sql;
use hylla_work::{
    Board, BoardQuery, BoardSearch, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkLimits,
    WorkNodeKind,
};
use seeded_board::{
    BoardRows, BoardShape, BoardStats, CARD_BODY, COMMENT_BODY, RECIPIENT, SEGMENT_TABLES,
    SeededBoard, WRITER, author, cascade, count_differences, seed_in_bulk, seed_in_bulk_as,
    seed_through_real_calls,
};

#[tokio::test]
async fn seeded_board_matches_the_real_calls() {
    let shape = BoardShape {
        columns: vec![("backlog".to_owned(), 5), ("ready".to_owned(), 3)],
        plain_comments: 2,
        addressed_comments: 2,
    };
    let real = seed_through_real_calls(&shape).await;
    let bulk = seed_in_bulk(&shape).await;
    assert_eq!(real.cards, bulk.cards, "the same cards in the same order");
    let real_stats = BoardStats::read(&real.path);
    let differences = count_differences(&real_stats, &BoardStats::read(&bulk.path));
    assert!(differences.is_empty(), "{differences:#?}");
    let real_rows = BoardRows::read(&real.path);
    assert_eq!(real_rows, BoardRows::read(&bulk.path));
    assert!(!real_rows.routes.is_empty(), "the routes are compared too");

    // The comparison sees a board one comment a card short.
    let short = seed_in_bulk(&BoardShape {
        plain_comments: 1,
        ..shape
    })
    .await;
    assert!(!count_differences(&real_stats, &BoardStats::read(&short.path)).is_empty());
    assert_ne!(real_rows, BoardRows::read(&short.path));
}

/// Actions in each measured batch. Each lands in a few milliseconds, and fifty
/// keep one page of noise under 82 bytes an action.
const N: i64 = 50;

/// Boards the write budgets are measured on, each seeded and written on its own.
/// Every write mints random uuids, some of them keys of unique indexes (each row's
/// own `uuid`, and the key of the comment a board change writes), so where those
/// keys land in their B-trees, and so how many pages split, differs from one run of
/// the same writes to the next: one board's batch of fifty card creates measured
/// from 2,457 to 3,031 used bytes an action. Pages are judged on the median of
/// these boards, which holds still where one board does not; a page more an action
/// moves every board's batch, and so the median, by the whole page. Payload and
/// rows are judged on every board, as they do not hang on where a key lands.
const BOARDS: usize = 5;

/// A budget allows this share of noise either way: the B-tree pages a random uuid
/// lands on, and the last digits of a time.
const PAYLOAD_TOLERANCE_PERCENT: i64 = 5;
const PAYLOAD_TOLERANCE_BYTES: i64 = 16;
/// Pages are counted whole, so a page split lands on whichever action makes it.
const PAGE_TOLERANCE_PERCENT: i64 = 15;
const PAGE_TOLERANCE_PAGES: i64 = 4;

/// What one action may cost. Bytes are per action; rows are per batch of [`N`].
struct WriteBudget {
    action: &'static str,
    /// Pages in use after a full checkpoint, with the full-text index merged, in
    /// bytes: the file's growth, apart from pages an earlier action freed, which
    /// the file reuses before it grows.
    used: i64,
    /// Payload bytes, by table with its indexes; a table left out must not grow.
    payload: &'static [(&'static str, i64)],
    /// Rows, by table, apart from [`SEGMENT_TABLES`]; a table left out gains none.
    rows: &'static [(&'static str, i64)],
    /// `(rows, open rows)` by node kind, every kind included, so a queue,
    /// assignment or queue-event row a write adds cannot pass unseen.
    kinds: &'static [(&'static str, i64, i64)],
    /// `(rows, open rows)` by edge relation.
    relations: &'static [(&'static str, i64, i64)],
}

/// What one batch of actions changed.
#[derive(Clone)]
struct Measured {
    used: i64,
    file: i64,
    page_size: i64,
    payload: BTreeMap<String, i64>,
    rows: BTreeMap<String, i64>,
    kinds: BTreeMap<String, (i64, i64)>,
    relations: BTreeMap<String, (i64, i64)>,
    ms: f64,
}

fn used_bytes(s: &BoardStats) -> i64 {
    (s.page_count - s.freelist_count) * s.page_size
}

fn file_bytes(s: &BoardStats) -> i64 {
    i64::try_from(s.file_bytes).expect("size")
}

fn page_tolerance(budget: i64, page_size: i64, actions: i64) -> i64 {
    (budget * PAGE_TOLERANCE_PERCENT / 100).max(PAGE_TOLERANCE_PAGES * page_size / actions)
}

fn measured(before: &BoardStats, after: &BoardStats, ms: f64) -> Measured {
    fn changed<K: Ord + Clone, V: Copy + Default + PartialEq>(
        before: &BTreeMap<K, V>,
        after: &BTreeMap<K, V>,
        minus: impl Fn(V, V) -> V,
    ) -> BTreeMap<K, V> {
        after
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    minus(*v, before.get(k).copied().unwrap_or_default()),
                )
            })
            .chain(
                before
                    .iter()
                    .filter(|(k, _)| !after.contains_key(*k))
                    .map(|(k, v)| (k.clone(), minus(V::default(), *v))),
            )
            .filter(|(_, v)| *v != V::default())
            .collect()
    }
    let payload = |s: &BoardStats| -> BTreeMap<String, i64> {
        s.table_bytes
            .iter()
            .map(|(t, (_, p))| (t.clone(), *p))
            .collect()
    };
    let rows = |s: &BoardStats| -> BTreeMap<String, i64> {
        s.table_rows
            .iter()
            .filter(|(t, _)| !SEGMENT_TABLES.contains(&t.as_str()))
            .map(|(t, r)| (t.clone(), *r))
            .collect()
    };
    let kinds = |s: &BoardStats| -> BTreeMap<String, (i64, i64)> {
        s.kinds
            .iter()
            .map(|(k, (r, o, _))| (k.clone(), (*r, *o)))
            .collect()
    };
    let pair = |a: (i64, i64), b: (i64, i64)| (a.0 - b.0, a.1 - b.1);
    Measured {
        used: used_bytes(after) - used_bytes(before),
        file: file_bytes(after) - file_bytes(before),
        page_size: after.page_size,
        payload: changed(&payload(before), &payload(after), |a, b| (a - b) / N),
        rows: changed(&rows(before), &rows(after), |a, b| a - b),
        kinds: changed(&kinds(before), &kinds(after), pair),
        relations: changed(&before.relations, &after.relations, pair),
        ms,
    }
}

/// A measured cost against its budget, both per action; `None` when within.
fn judged(what: &str, measured: i64, budget: i64, tolerance: i64) -> Option<String> {
    if measured > budget + tolerance {
        Some(format!(
            "{what}: {measured} is over its budget of {budget} (tolerance {tolerance})"
        ))
    } else if measured < budget - tolerance {
        Some(format!(
            "{what}: {measured} is under its budget of {budget} (tolerance {tolerance}); lower the budget"
        ))
    } else {
        None
    }
}

fn exact<V: PartialEq + std::fmt::Debug>(
    what: &str,
    measured: &BTreeMap<String, V>,
    budget: BTreeMap<String, V>,
) -> Option<String> {
    (*measured != budget).then(|| format!("{what}: measured {measured:?}, budget {budget:?}"))
}

/// The middle value of `values`, which are one per board.
fn median(mut values: Vec<i64>) -> i64 {
    values.sort_unstable();
    values[values.len() / 2]
}

/// The used page bytes of `m`, the median of its boards, against `budget`.
fn check_pages(budget: &WriteBudget, m: &Measured) -> Option<String> {
    judged(
        "used page bytes, the median of every board",
        m.used / N,
        budget.used,
        page_tolerance(budget.used, m.page_size, N),
    )
    .map(|f| format!("{}: {f}", budget.action))
}

/// Payload and rows of one board's batch against `budget`.
fn check_rows(budget: &WriteBudget, m: &Measured) -> Vec<String> {
    let mut failures = Vec::new();
    let mut tables: Vec<&str> = m.payload.keys().map(String::as_str).collect();
    tables.extend(budget.payload.iter().map(|(t, _)| *t));
    tables.sort_unstable();
    tables.dedup();
    for table in tables {
        let measured = m.payload.get(table).copied().unwrap_or(0);
        let allowed = budget
            .payload
            .iter()
            .find(|(t, _)| *t == table)
            .map_or(0, |(_, b)| *b);
        let tolerance = allowed.abs() * PAYLOAD_TOLERANCE_PERCENT / 100 + PAYLOAD_TOLERANCE_BYTES;
        failures.extend(judged(
            &format!("{table} payload bytes"),
            measured,
            allowed,
            tolerance,
        ));
    }
    failures.extend(exact(
        "rows by table",
        &m.rows,
        budget
            .rows
            .iter()
            .map(|(t, r)| ((*t).to_owned(), *r))
            .collect(),
    ));
    failures.extend(exact(
        "rows by node kind",
        &m.kinds,
        budget
            .kinds
            .iter()
            .map(|(k, r, o)| ((*k).to_owned(), (*r, *o)))
            .collect(),
    ));
    failures.extend(exact(
        "rows by edge relation",
        &m.relations,
        budget
            .relations
            .iter()
            .map(|(k, r, o)| ((*k).to_owned(), (*r, *o)))
            .collect(),
    ));
    failures
        .into_iter()
        .map(|f| format!("{}: {f}", budget.action))
        .collect()
}

fn print(budget: &WriteBudget, m: &Measured) {
    println!(
        "\n{:<44} {:>6.1} ms/action  used pages {:>6} B/action  file {:>6} B/action",
        budget.action,
        m.ms / N as f64,
        m.used / N,
        m.file / N
    );
    println!(
        "  {:<32} {:>16} {:>12}",
        "table", "payload B/action", "rows/batch"
    );
    let mut tables: Vec<&String> = m.payload.keys().chain(m.rows.keys()).collect();
    tables.sort_unstable();
    tables.dedup();
    for table in tables {
        println!(
            "  {table:<32} {:>16} {:>12}",
            m.payload.get(table).copied().unwrap_or(0),
            m.rows.get(table).copied().unwrap_or(0)
        );
    }
    for (kind, (rows, open)) in &m.kinds {
        println!("  node {kind:<27} rows/batch {rows:>5}  open/batch {open:>5}");
    }
    for (relation, (rows, open)) in &m.relations {
        println!("  edge {relation:<27} rows/batch {rows:>5}  open/batch {open:>5}");
    }
}

/// The measured cost as a budget literal.
fn as_rust(action: &str, m: &Measured) -> String {
    let list = |items: Vec<String>| items.join(", ");
    format!(
        "WriteBudget {{\n    action: {action:?},\n    used: {},\n    payload: &[{}],\n    rows: &[{}],\n    kinds: &[{}],\n    relations: &[{}],\n}},",
        m.used / N,
        list(
            m.payload
                .iter()
                .map(|(t, b)| format!("({t:?}, {b})"))
                .collect()
        ),
        list(
            m.rows
                .iter()
                .map(|(t, r)| format!("({t:?}, {r})"))
                .collect()
        ),
        list(
            m.kinds
                .iter()
                .map(|(k, (r, o))| format!("({k:?}, {r}, {o})"))
                .collect()
        ),
        list(
            m.relations
                .iter()
                .map(|(k, (r, o))| format!("({k:?}, {r}, {o})"))
                .collect()
        ),
    )
}

/// `work.db` file growth per action, over every batch below in turn: one file
/// reuses what one action frees for the next, so the file is judged as a whole.
const FILE_GROWTH: i64 = 11_468;

// The embed queue: each new piece of board text written leaves one waiting row
// in `board_embed_queue`, the piece's key and no text, about 120 bytes, and its
// entry in the worker's due index, the scope, the due time and the key, about 75
// bytes more. The row
// is deleted when the piece is embedded; a piece held back by policy, failed or
// too long keeps it. A write that closes a card's version and opens the next
// moves its row to the new key, so it adds none. A board-change comment holds
// no text to embed and queues nothing. Card
// core-board-text-is-embedded-at-write-in-the-background-2026-11-14.
const WRITE_BUDGETS: [WriteBudget; 8] = [
    WriteBudget {
        action: "card create",
        // With the embed queue's row and its index pages.
        used: 2949,
        payload: &[
            // The embed queue's row and its due-index entry.
            ("board_embed_queue", 187),
            ("nodes", 1405),
            ("nodes_fts", 320),
            ("snapshots", 173),
            ("work_addressed_versions", 339),
        ],
        rows: &[
            // The embed queue.
            ("board_embed_queue", 50),
            ("nodes", 100),
            ("nodes_fts", 100),
            ("nodes_fts_docsize", 100),
            ("snapshots", 50),
            ("work_addressed_versions", 50),
        ],
        // Each card write closes its column's node and writes the next version.
        kinds: &[("work.card", 50, 50), ("work.column", 50, 0)],
        relations: &[],
    },
    WriteBudget {
        action: "plain comment",
        used: 2949,
        payload: &[
            // The embed queue's row and its due-index entry.
            ("board_embed_queue", 198),
            ("edges", 681),
            ("nodes", 663),
            ("nodes_fts", 192),
            ("snapshots", 173),
            ("work_addressed_versions", 302),
        ],
        rows: &[
            // The embed queue.
            ("board_embed_queue", 50),
            ("edges", 50),
            ("nodes", 50),
            ("nodes_fts", 50),
            ("nodes_fts_docsize", 50),
            ("snapshots", 50),
            ("work_addressed_versions", 50),
        ],
        kinds: &[("work.comment", 50, 50)],
        relations: &[("on", 50, 50)],
    },
    WriteBudget {
        action: "addressed comment + Delivered + Received",
        used: 9256,
        payload: &[
            // The embed queue's row and its due-index entry.
            ("board_embed_queue", 206),
            ("edges", 2157),
            ("nodes", 2425),
            ("nodes_fts", 578),
            ("snapshots", 519),
            ("work_addressed_routes", 290),
            ("work_addressed_versions", 324),
            ("work_receipt_routes", 843),
        ],
        rows: &[
            // The embed queue.
            ("board_embed_queue", 50),
            ("edges", 150),
            ("nodes", 150),
            ("nodes_fts", 150),
            ("nodes_fts_docsize", 150),
            ("snapshots", 150),
            ("work_addressed_routes", 50),
            ("work_addressed_versions", 50),
            ("work_receipt_routes", 100),
        ],
        kinds: &[("work.comment", 50, 50), ("work.receipt", 100, 100)],
        relations: &[("on", 50, 50), ("receipt_of", 100, 100)],
    },
    WriteBudget {
        action: "move inside a 500-card column",
        used: 29327,
        // Each move writes the column's whole order, every card's id, again.
        payload: &[
            ("edges", 742),
            ("nodes", 20253),
            ("nodes_fts", 6286),
            ("snapshots", 176),
            ("work_addressed_versions", 423),
        ],
        rows: &[
            ("edges", 50),
            ("nodes", 101),
            ("nodes_fts", 101),
            ("nodes_fts_docsize", 101),
            ("snapshots", 51),
            ("work_addressed_versions", 50),
        ],
        kinds: &[("work.comment", 50, 50), ("work.order", 51, 1)],
        relations: &[("on", 50, 50)],
    },
    WriteBudget {
        action: "move across columns",
        used: 30638,
        // The card leaves the order the moves above wrote, so that order is
        // written again, whole, on every move.
        payload: &[
            ("edges", 742),
            ("nodes", 20694),
            ("nodes_fts", 6261),
            ("snapshots", 173),
            ("work_addressed_versions", 743),
        ],
        rows: &[
            ("edges", 50),
            ("nodes", 200),
            ("nodes_fts", 200),
            ("nodes_fts_docsize", 200),
            ("snapshots", 50),
            ("work_addressed_versions", 100),
        ],
        kinds: &[
            ("work.card", 50, 0),
            ("work.column", 50, 1),
            ("work.comment", 50, 50),
            ("work.order", 50, 0),
        ],
        relations: &[("on", 50, 50)],
    },
    WriteBudget {
        action: "card text edit, 2 KB body",
        used: 7454,
        payload: &[
            ("edges", 742),
            ("nodes", 3592),
            ("nodes_fts", 450),
            ("snapshots", 173),
            ("work_addressed_versions", 742),
        ],
        rows: &[
            ("edges", 50),
            ("nodes", 100),
            ("nodes_fts", 100),
            ("nodes_fts_docsize", 100),
            ("snapshots", 50),
            ("work_addressed_versions", 100),
        ],
        kinds: &[("work.card", 50, 0), ("work.comment", 50, 50)],
        relations: &[("on", 50, 50)],
    },
    WriteBudget {
        action: "pin",
        used: 4833,
        payload: &[
            ("edges", 742),
            ("nodes", 1599),
            ("nodes_fts", 456),
            ("snapshots", 173),
            ("work_addressed_versions", 730),
        ],
        rows: &[
            ("edges", 50),
            ("nodes", 100),
            ("nodes_fts", 100),
            ("nodes_fts_docsize", 100),
            ("snapshots", 50),
            ("work_addressed_versions", 100),
        ],
        kinds: &[("work.card", 50, 0), ("work.comment", 50, 50)],
        relations: &[("on", 50, 50)],
    },
    WriteBudget {
        action: "archive",
        used: 4341,
        payload: &[
            ("edges", 742),
            ("nodes", 1587),
            ("nodes_fts", 440),
            ("snapshots", 173),
            ("work_addressed_versions", 734),
        ],
        rows: &[
            ("edges", 50),
            ("nodes", 100),
            ("nodes_fts", 100),
            ("nodes_fts_docsize", 100),
            ("snapshots", 50),
            ("work_addressed_versions", 100),
        ],
        kinds: &[("work.card", 50, 0), ("work.comment", 50, 50)],
        relations: &[("on", 50, 50)],
    },
];

/// The board every write budget is measured on: one 500-card column, each card
/// with a plain comment and an addressed one its recipient has read.
fn write_board() -> BoardShape {
    BoardShape {
        columns: vec![("backlog".to_owned(), 500)],
        plain_comments: 1,
        addressed_comments: 1,
    }
}

/// What every write batch changed on one board, in [`WRITE_BUDGETS`] order, and
/// the board's file growth per action over them all.
struct BoardRun {
    batches: Vec<Measured>,
    file: i64,
    page_size: i64,
}

/// Seeds one board and writes every batch of [`WRITE_BUDGETS`] on it in turn.
async fn write_every_batch() -> BoardRun {
    write_every_batch_as(BoardFormat::Legacy).await
}

/// [`write_every_batch`] on a board file of `format`.
async fn write_every_batch_as(format: BoardFormat) -> BoardRun {
    let started = Instant::now();
    let SeededBoard {
        path,
        work,
        settings,
        cards,
        dir: _dir,
    } = seed_in_bulk_as(&write_board(), format).await;
    println!(
        "seeded 500 cards in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let board = Board::new(&work, &settings);
    let by = author(WRITER);
    let recipient = author(RECIPIENT);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let declared = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let n = usize::try_from(N).expect("batch size");
    // Each action takes cards no earlier one touched, so none finds its card
    // already as asked.
    let mut untouched = cards.chunks(n).map(<[NodeId]>::to_vec);
    let mut next_cards = || untouched.next().expect("cards enough for every batch");

    let mut batches = Vec::with_capacity(WRITE_BUDGETS.len());
    let first = BoardStats::read_merged(&path);
    let mut stats = first.clone();
    for budget in &WRITE_BUDGETS {
        let picked = next_cards();
        let started = Instant::now();
        for (i, id) in picked.iter().enumerate() {
            let comment = |key: String, to: Vec<String>| NewWorkNode {
                kind: WorkNodeKind::Comment,
                key,
                author: by.clone(),
                body: COMMENT_BODY.to_owned(),
                to,
            };
            match budget.action {
                "card create" => {
                    work.create_card(
                        hylla_work::NewCard {
                            key: format!("measured-{i:05}"),
                            author: by.clone(),
                            title: format!("Measured card {i:05}"),
                            column: "backlog".to_owned(),
                            body: CARD_BODY.to_owned(),
                            to: Vec::new(),
                        },
                        &declared,
                    )
                    .await
                    .expect("card");
                }
                "plain comment" => {
                    work.create(
                        comment(format!("measured-plain-{i}"), Vec::new()),
                        &[(WorkEdgeKind::On, id.clone())],
                    )
                    .await
                    .expect("comment");
                }
                "addressed comment + Delivered + Received" => {
                    let item = work
                        .create(
                            comment(
                                format!("measured-addressed-{i}"),
                                vec![RECIPIENT.to_owned()],
                            ),
                            &[(WorkEdgeKind::On, id.clone())],
                        )
                        .await
                        .expect("addressed comment");
                    // As the board channel records a hand-over, then `hylla_card_ack`.
                    work.record_receipts(
                        std::slice::from_ref(&item.id),
                        &recipient,
                        ReceiptStage::Delivered,
                    )
                    .await
                    .expect("delivered");
                    work.record_receipt(&item.id, &recipient, ReceiptStage::Received)
                        .await
                        .expect("received");
                }
                "move inside a 500-card column" => {
                    let card = work.node(id).await.expect("card");
                    let out = board
                        .place_outcome(&card, &by, "backlog", Some(10 + 7 * i))
                        .await
                        .expect("move");
                    assert!(out.changed, "the move lands");
                }
                "move across columns" => {
                    let card = work.node(id).await.expect("card");
                    let out = board
                        .place_outcome(&card, &by, "ready", None)
                        .await
                        .expect("move");
                    assert!(out.changed, "the move lands");
                }
                "card text edit, 2 KB body" => {
                    let card = work.node(id).await.expect("card");
                    board
                        .edit(
                            &card,
                            &by,
                            None,
                            Some(format!("{i:05} {}", "x".repeat(2042))),
                            &limits,
                        )
                        .await
                        .expect("edit");
                }
                "pin" => {
                    let card = work.node(id).await.expect("card");
                    board.pin(&card, &by, true).await.expect("pin");
                }
                "archive" => {
                    let card = work.node(id).await.expect("card");
                    board.archive(&card, &by, true).await.expect("archive");
                }
                other => panic!("no action {other}"),
            }
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let after = BoardStats::read_merged(&path);
        batches.push(measured(&stats, &after, ms));
        stats = after;
    }
    BoardRun {
        batches,
        file: (file_bytes(&stats) - file_bytes(&first)) / (N * batch_count()),
        page_size: stats.page_size,
    }
}

fn batch_count() -> i64 {
    i64::try_from(WRITE_BUDGETS.len()).expect("count")
}

#[tokio::test(flavor = "multi_thread")]
async fn each_board_write_stays_within_its_byte_and_row_budget() {
    let started = Instant::now();
    // Each board is its own files and its own graph, so they are written at once.
    let tasks: Vec<_> = (0..BOARDS)
        .map(|_| tokio::spawn(write_every_batch()))
        .collect();
    let mut runs = Vec::with_capacity(BOARDS);
    for task in tasks {
        runs.push(task.await.expect("board run"));
    }

    let mut failures = Vec::new();
    let mut results = Vec::new();
    for (i, budget) in WRITE_BUDGETS.iter().enumerate() {
        for (board, run) in runs.iter().enumerate() {
            failures.extend(
                check_rows(budget, &run.batches[i])
                    .into_iter()
                    .map(|f| format!("board {board}: {f}")),
            );
        }
        let used: Vec<i64> = runs.iter().map(|run| run.batches[i].used).collect();
        let m = Measured {
            used: median(used.clone()),
            ..runs[0].batches[i].clone()
        };
        print(budget, &m);
        println!(
            "  used pages B/action on each board: {:?}",
            used.iter().map(|u| u / N).collect::<Vec<_>>()
        );
        failures.extend(check_pages(budget, &m));
        results.push((budget, m));
    }

    let actions = N * batch_count();
    let files: Vec<i64> = runs.iter().map(|run| run.file).collect();
    let file = median(files.clone());
    println!("\nwork.db file growth over every batch: {file} B/action, the median of {files:?}");
    failures.extend(judged(
        "file growth over every batch, per action, the median of every board",
        file,
        FILE_GROWTH,
        page_tolerance(FILE_GROWTH, runs[0].page_size, actions),
    ));
    if !failures.is_empty() {
        println!("\nmeasured budgets, pages the median of every board:");
        for (budget, m) in &results {
            println!("{}", as_rust(budget.action, m));
        }
    }
    println!("\nwhole test {:.1} s", started.elapsed().as_secs_f64());
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Payload rows the real adapter's reader decodes during `read`.
async fn rows_read<T>(work: &WorkGraph, read: impl std::future::Future<Output = T>) -> (T, u64) {
    let before = work.reader_payload_row_count().expect("real adapter");
    let out = read.await;
    (
        out,
        work.reader_payload_row_count().expect("real adapter") - before,
    )
}

/// What each hot read may read on a board of one size, in payload rows.
#[derive(Debug, PartialEq, Eq)]
struct ReadBudget {
    /// One card's thread, as a card open reads it.
    card_open: u64,
    /// A keyword board search for one card's number.
    keyword_search: u64,
    /// The recipient read of one channel poll after one new addressed comment,
    /// over the view the poll before it kept.
    channel_poll: u64,
    /// What a serve reads at start to finish settings decisions, with none to finish.
    finish_decided: u64,
}

/// A board of `cards` spread over five columns, each card with two plain comments
/// and one addressed comment its recipient has read.
fn read_board(cards: usize) -> BoardShape {
    let columns = ["backlog", "ready", "running", "blocked", "done"];
    BoardShape {
        columns: columns
            .iter()
            .enumerate()
            .map(|(i, c)| ((*c).to_owned(), cards / 5 + usize::from(i < cards % 5)))
            .collect(),
        plain_comments: 2,
        addressed_comments: 1,
    }
}

async fn measure_reads(cards: usize) -> ReadBudget {
    let started = Instant::now();
    let board = seed_in_bulk(&read_board(cards)).await;
    let seeded = started.elapsed();
    let work = &board.work;
    let at = work.high_water().await.expect("pin");

    let (thread, card_open) = rows_read(work, work.card_thread_head_at(&board.cards[42], at)).await;
    thread.expect("card open");

    let search = BoardSearch {
        query: Some(BoardQuery::Keyword("00042".to_owned())),
        every_word: true,
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let searched = Instant::now();
    let (page, keyword_search) = rows_read(
        work,
        work.search_board_deciding(&search, None, Some(&board.settings)),
    )
    .await;
    let search_ms = searched.elapsed().as_secs_f64() * 1000.0;
    let page = page.expect("search");
    // What the same search costs read from the whole board, beside it.
    let searched = Instant::now();
    let whole = work
        .search_board_whole_read(&search, Some(&board.settings))
        .await
        .expect("whole read");
    let whole_ms = searched.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(whole.cards, page.cards, "both reads find the same cards");
    // A page of cards with no query: where every card sits, the one read that
    // grows with the board, and twenty rows.
    let searched = Instant::now();
    let listed = work
        .search_board_deciding(
            &BoardSearch {
                limit: NonZeroUsize::new(20),
                ..BoardSearch::default()
            },
            None,
            Some(&board.settings),
        )
        .await
        .expect("no query");
    let listed_ms = searched.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(listed.matched, hylla_work::MatchCount::Exactly(cards));
    assert!(
        page.cards
            .iter()
            .any(|c| c.key == seeded_board::card_key(42)),
        "the search finds its card"
    );

    let names = vec![RECIPIENT.to_owned()];
    let (view, _, _) = work
        .recipient_head_cached_at(&names, at, None)
        .await
        .expect("first poll");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "polled".to_owned(),
            author: author(WRITER),
            body: COMMENT_BODY.to_owned(),
            to: names.clone(),
        },
        &[(WorkEdgeKind::On, board.cards[7].clone())],
    )
    .await
    .expect("addressed comment");
    let at = work.high_water().await.expect("pin");
    let (poll, channel_poll) =
        rows_read(work, work.recipient_head_cached_at(&names, at, Some(&view))).await;
    poll.expect("second poll");

    let (finished, finish_decided) = rows_read(
        work,
        hylla_work::settings_request::finish_decided(work, &board.settings, &author("developer")),
    )
    .await;
    assert!(finished.expect("finish decided").answered.is_empty());

    let reads = ReadBudget {
        card_open,
        keyword_search,
        channel_poll,
        finish_decided,
    };
    println!(
        "\nreads on {cards} cards (seeded in {:.1} s, keyword search {search_ms:.1} ms, {whole_ms:.1} ms from the whole board, a page with no query {listed_ms:.1} ms, whole test {:.1} s): {reads:?}",
        seeded.as_secs_f64(),
        started.elapsed().as_secs_f64()
    );
    reads
}

// Each card holds six rows: itself, its three comments and the two receipts.
// The keyword search reads the rows its hits name on the card it keeps: the
// card's own row, for its title and text, and its three comments, whose keys
// hold the number, to see the word is in no comment's text. The serve-start
// read, with nothing to finish, reads none. The channel poll reads two a card,
// so it grows with the board; card speed-3-card-scoped-reads-2026-11-12 brings
// it down to what it names, and lowers its budget as it does.
const READS_AT_500: ReadBudget = ReadBudget {
    card_open: 6,
    keyword_search: 4,
    channel_poll: 1_002,
    finish_decided: 0,
};

const READS_AT_3500: ReadBudget = ReadBudget {
    card_open: 6,
    keyword_search: 4,
    channel_poll: 7_002,
    finish_decided: 0,
};

#[tokio::test]
async fn each_hot_read_stays_within_its_row_budget_at_500_cards() {
    assert_eq!(measure_reads(500).await, READS_AT_500);
}

#[tokio::test]
async fn each_hot_read_stays_within_its_row_budget_at_3500_cards() {
    assert_eq!(measure_reads(3_500).await, READS_AT_3500);
}

/// Rows the keyword search for one card's number reads on a Compact board of
/// `cards`, as [`measure_reads`] makes and runs it.
async fn compact_keyword_reads(cards: usize) -> u64 {
    let board = seed_in_bulk_as(&read_board(cards), BoardFormat::Compact).await;
    let work = &board.work;
    let search = BoardSearch {
        query: Some(BoardQuery::Keyword("00042".to_owned())),
        every_word: true,
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let searched = Instant::now();
    let (page, rows) = rows_read(
        work,
        work.search_board_deciding(&search, None, Some(&board.settings)),
    )
    .await;
    let search_ms = searched.elapsed().as_secs_f64() * 1000.0;
    let page = page.expect("search");
    let whole = work
        .search_board_whole_read(&search, Some(&board.settings))
        .await
        .expect("whole read");
    assert_eq!(whole.cards, page.cards, "both reads find the same cards");
    assert_eq!(
        page.cards
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec![seeded_board::card_key(42)],
        "the search finds its card"
    );
    println!("Compact keyword search on {cards} cards: {rows} rows read, {search_ms:.1} ms");
    rows
}

// The Compact index holds no comment key, so the search reads the card's own
// row alone. Receipts, routes and notices on Compact (P7, P8) are measured when
// they land, so only this read is held here.
const KEYWORD_READS_AT_500_COMPACT: u64 = 1;
const KEYWORD_READS_AT_3500_COMPACT: u64 = 1;

#[tokio::test]
async fn a_compact_keyword_search_reads_its_one_card_at_any_board_size() {
    assert_eq!(
        compact_keyword_reads(500).await,
        KEYWORD_READS_AT_500_COMPACT
    );
    assert_eq!(
        compact_keyword_reads(3_500).await,
        KEYWORD_READS_AT_3500_COMPACT
    );
}

/// The card keys a keyword search for `text` returns on `board`, with the
/// payload rows and SQLite VM steps it reads, as [`measure_reads`] runs it.
async fn keyword_cost(board: &SeededBoard, text: &str) -> (Vec<String>, u64, u64) {
    let work = &board.work;
    let search = BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        every_word: true,
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let steps = work.reader_vm_step_count().expect("real adapter");
    let (page, rows) = rows_read(
        work,
        work.search_board_deciding(&search, None, Some(&board.settings)),
    )
    .await;
    let steps = work.reader_vm_step_count().expect("real adapter") - steps;
    let keys = page
        .expect("search")
        .cards
        .into_iter()
        .map(|c| c.key)
        .collect();
    (keys, rows, steps)
}

/// The most payload rows a Compact keyword page of twenty may read: each of its
/// cards' rows of text (a card and its three comments on the read board) for
/// its reasons, and a row more a card for its title.
const COMPACT_PAGE_ROWS_MOST: u64 = 20 * 4 + 20;

/// A page of a Compact keyword search reads its own cards' rows alone, however
/// many cards match: a word every card's text holds, a beginning every card's
/// title holds, and one letter that begins a word of every row of text. The
/// page is the whole board read's.
#[tokio::test]
async fn a_compact_keyword_page_reads_its_own_cards_alone_at_any_board_size() {
    let texts = ["card ", "seed", "a"];
    let mut rows = Vec::new();
    for cards in [500, 3_500] {
        let board = seed_in_bulk_as(&read_board(cards), BoardFormat::Compact).await;
        let mut at_size = Vec::new();
        for text in texts {
            let (keys, read, steps) = keyword_cost(&board, text).await;
            println!("Compact page of {text:?} on {cards} cards: {read} rows, {steps} VM steps");
            assert_eq!(keys.len(), 20, "{cards} {text:?}: a full page");
            let search = BoardSearch {
                query: Some(BoardQuery::Keyword(text.to_owned())),
                every_word: true,
                limit: NonZeroUsize::new(20),
                ..BoardSearch::default()
            };
            let page = board
                .work
                .search_board_deciding(&search, None, Some(&board.settings))
                .await
                .expect("search");
            let whole = board
                .work
                .search_board_whole_read(&search, Some(&board.settings))
                .await
                .expect("whole read");
            assert_eq!(
                (&page.cards, &page.next_cursor),
                (&whole.cards, &whole.next_cursor),
                "{cards} {text:?}: the whole board read's page"
            );
            assert_eq!(
                whole.matched,
                hylla_work::MatchCount::Exactly(cards),
                "{cards} {text:?}: every card matches"
            );
            // The page stops reading once it is full, so it may only know a floor.
            assert!(
                (20..=cards).contains(&page.matched.known()),
                "{cards} {text:?}: {:?} names between a page and every card",
                page.matched
            );
            at_size.push(read);
        }
        rows.push(at_size);
    }
    assert_eq!(
        rows[0], rows[1],
        "{texts:?}: the same rows on 500 and 3500 cards"
    );
    assert!(
        rows[1].iter().all(|read| *read <= COMPACT_PAGE_ROWS_MOST),
        "{texts:?}: {:?} rows, at most {COMPACT_PAGE_ROWS_MOST}",
        rows[1]
    );
}

/// A version uuid whose first word begins with the digits the keyword search
/// of [`measure_reads`] types, `00042`, as one random v4 uuid in about a
/// million does.
const PLANTED_UUID: &str = "00042fab-7e57-4a1a-9b1b-cafe12345678";

/// The 500-card read board with [`PLANTED_UUID`] as the stored version uuid
/// of one comment on card 7, as a real write that drew it would store it.
async fn board_with_planted_uuid(format: BoardFormat) -> SeededBoard {
    let board = seed_in_bulk_as(&read_board(500), format).await;
    let comment = board
        .work
        .id_for(WorkNodeKind::Comment, &seeded_board::plain_key(7, 0))
        .expect("comment id");
    seeded_board::edited(board, |conn| {
        let content: String = conn
            .query_row(
                &format!(
                    "SELECT content FROM nodes WHERE node_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [comment.as_str()],
                |r| r.get(0),
            )
            .expect("the comment's row");
        let mut content: serde_json::Value = serde_json::from_str(&content).expect("json");
        content["uuid"] = serde_json::json!(PLANTED_UUID);
        // The `nodes` update triggers index the new content as a write would.
        let changed = conn
            .execute(
                &format!(
                    "UPDATE nodes SET content = ?1 WHERE node_id = ?2 AND {open}",
                    open = open_sql("")
                ),
                rusqlite::params![content.to_string(), comment.as_str()],
            )
            .expect("plant the uuid");
        assert_eq!(changed, 1, "one open version of the comment");
    })
    .await
}

// A person types as they search, so the last word of a keyword query matches
// every indexed word it begins. The Legacy index holds each row's whole JSON
// content, the version uuid with it, and splits a uuid into words at its
// dashes, so a prefix search reads the full row of any card or comment whose
// uuid has a word beginning with the typed characters: one row more, the same
// cards found. The Compact index holds plain text alone. The Legacy cost is
// tracked on card slow-legacy-prefix-search-reads-envelope-matches-2026-11-13.
#[tokio::test]
async fn a_legacy_prefix_search_also_reads_a_row_whose_stored_uuid_begins_with_the_typed_characters()
 {
    let expected = vec![seeded_board::card_key(42)];
    let legacy = seed_in_bulk_as(&read_board(500), BoardFormat::Legacy).await;
    let (keys, unplanted, _) = keyword_cost(&legacy, "00042").await;
    assert_eq!(keys, expected);
    assert_eq!(unplanted, READS_AT_500.keyword_search);
    drop(legacy);

    let planted = board_with_planted_uuid(BoardFormat::Legacy).await;
    let retries = planted.work.lock_retry_snapshot();
    let (keys, rows, _) = keyword_cost(&planted, "00042").await;
    println!(
        "Legacy, planted uuid: {rows} rows read, retries {retries:?} then {:?}",
        planted.work.lock_retry_snapshot()
    );
    assert_eq!(keys, expected, "the same card found");
    assert_eq!(rows, READS_AT_500.keyword_search + 1, "the planted row too");

    let planted = board_with_planted_uuid(BoardFormat::Compact).await;
    let (keys, rows, _) = keyword_cost(&planted, "00042").await;
    println!("Compact, planted uuid: {rows} rows read");
    assert_eq!(keys, expected, "the same card found");
    assert_eq!(
        rows, KEYWORD_READS_AT_500_COMPACT,
        "the planted uuid is not indexed"
    );
}

/// A search that finds nothing still reads where every card sits. That read is
/// driven by the live-card index on both board-file formats, so it never walks
/// the comment and receipt rows: the same cards with ten times the comments
/// cost the search no more VM steps. Card
/// slow-compact-card-places-unindexed-read-2026-11-13.
#[tokio::test]
async fn a_search_that_finds_nothing_costs_the_same_whatever_the_threads_hold() {
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let mut steps = Vec::new();
        for plain_comments in [2, 20] {
            let shape = BoardShape {
                plain_comments,
                ..read_board(250)
            };
            let board = seed_in_bulk_as(&shape, format).await;
            // Once first, so a connection opening is not counted.
            keyword_cost(&board, "zebra").await;
            let (keys, rows, cost) = keyword_cost(&board, "zebra").await;
            assert!(keys.is_empty(), "{format}: {keys:?}");
            assert_eq!(rows, 0, "{format}: nothing found, no row read");
            println!(
                "{format}, {plain_comments} comments a card: a search that finds nothing costs \
                 {cost} VM steps"
            );
            steps.push(cost);
        }
        assert_eq!(
            steps[0], steps[1],
            "{format}: VM steps with 2 comments a card and with 20"
        );
    }
}

/// How much a short prefix search reads on each format at 3,500 cards. A
/// measurement, not a budget: it prints its table and holds nothing.
#[tokio::test]
#[ignore = "a measurement run by hand: prints rows and VM steps of short prefix searches"]
async fn short_prefix_search_cost_on_each_format() {
    let queries = ["a", "a3", "2026", "seed", "zebra"];
    let mut table = Vec::new();
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let board = seed_in_bulk_as(&read_board(3_500), format).await;
        for query in queries {
            let started = Instant::now();
            let (keys, rows, steps) = keyword_cost(&board, query).await;
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            table.push(format!(
                "{format:<8} {query:<6} {rows:>7} rows {steps:>11} VM steps {ms:>8.1} ms {:>3} cards",
                keys.len()
            ));
        }
    }
    println!("\n{}", table.join("\n"));
}

/// Payload bytes a merged Compact index holds per row it indexes, on the
/// 500-card read board: a ratchet, as the write budgets are.
const COMPACT_INDEX_BYTES_PER_ROW: i64 = 58;

/// The Compact index holds plain text alone, so per row it indexes it holds
/// no more than the Legacy index holds per row; and it indexes fewer rows.
#[tokio::test]
async fn the_compact_index_holds_less_per_row_than_the_legacy_index() {
    let mut per_row = Vec::new();
    for (format, index) in [
        (BoardFormat::Legacy, "nodes_fts"),
        (BoardFormat::Compact, "board_text"),
    ] {
        let board = seed_in_bulk_as(&read_board(500), format).await;
        let stats = BoardStats::read_merged(&board.path);
        let payload = stats.table_bytes.get(index).expect("index bytes").1;
        let rows = stats.table_rows[&format!("{index}_docsize")];
        println!(
            "{format}: {index} holds {payload} payload bytes over {rows} rows, {} a row",
            payload / rows
        );
        per_row.push((payload / rows, rows));
    }
    let [(legacy, legacy_rows), (compact, compact_rows)] = per_row[..] else {
        unreachable!("two formats")
    };
    assert!(
        compact <= legacy,
        "{compact} B a row on Compact, {legacy} on Legacy"
    );
    assert!(
        compact_rows < legacy_rows,
        "{compact_rows} rows on Compact, {legacy_rows} on Legacy"
    );
    let tolerance =
        COMPACT_INDEX_BYTES_PER_ROW * PAYLOAD_TOLERANCE_PERCENT / 100 + PAYLOAD_TOLERANCE_BYTES;
    assert!(
        judged(
            "Compact index bytes a row",
            compact,
            COMPACT_INDEX_BYTES_PER_ROW,
            tolerance
        )
        .is_none(),
        "{compact} B a row against the ratchet of {COMPACT_INDEX_BYTES_PER_ROW}"
    );
}

/// Every write action on a Compact board writes no more to its keyword index
/// than the Legacy budget lets the Legacy index take for the same action.
#[tokio::test]
async fn each_compact_write_costs_its_index_no_more_than_legacy() {
    let run = write_every_batch_as(BoardFormat::Compact).await;
    let mut failures = Vec::new();
    for (budget, batch) in WRITE_BUDGETS.iter().zip(&run.batches) {
        let legacy = budget
            .payload
            .iter()
            .find(|(table, _)| *table == "nodes_fts")
            .map_or(0, |(_, bytes)| *bytes);
        let compact = batch.payload.get("board_text").copied().unwrap_or(0);
        println!(
            "{:<44} board_text {compact:>6} B/action, Legacy nodes_fts budget {legacy:>6} B/action",
            budget.action
        );
        if compact > legacy {
            failures.push(format!("{}: {compact} > {legacy}", budget.action));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// What each part of a search reads for a long sentence on a Compact board of
/// 8,000 cards, every card's text holding its vector: the rows the narrow read,
/// the keyword part, the meaning part and the page read, as
/// [`hylla_work::SearchRows`] counts them. The long sentence holds words every
/// card holds, so the keyword part's rows are its cost to cut. A mixed search
/// runs its two parts side by side, and each reads what it reads alone.
///
/// The counts are a ratchet, as the budgets above are: a change that moves one
/// fails and prints the new counts as Rust, so a saving is shown as a count.
#[tokio::test]
async fn what_each_part_of_a_search_reads_for_a_long_sentence_on_8000_cards() {
    use futures::TryStreamExt;
    use hylla_config::Layer;
    use hylla_model::{ArtifactRef, EmbeddingFacet, Node, NodeQuery, Scope, UnitWeight};
    use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};
    use hylla_test_support::fixture_server::{
        bag_of_words_vector, spawn_bag_of_words_embeddings_server,
    };
    use hylla_work::{BoardEmbedder, BoardVectors, MixedWeights, SearchRows, SearchSteps};

    const DIM: u32 = 16;
    const CARDS: usize = 8_000;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, "providerrefusesthis");
    let spread = ["backlog", "ready", "running", "blocked", "done"];
    let board = seed_in_bulk_as(
        &BoardShape {
            columns: spread
                .iter()
                .map(|c| ((*c).to_owned(), CARDS / spread.len()))
                .collect(),
            plain_comments: 2,
            addressed_comments: 1,
        },
        BoardFormat::Compact,
    )
    .await;
    let work = &board.work;
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/fixture-bag-of-words\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    let embedder = BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("the declared route resolves: {}", e.explain()));
    let vectors = BoardVectors::open(work, &cascade(), embedder, -1.0)
        .await
        .expect("vectors");

    // Each card's text holds its vector, as the board's embed worker stores it.
    let head = work.head().await.expect("head");
    let rows: Vec<Node> = work
        .storage()
        .nodes(NodeQuery {
            kinds: vec![WorkNodeKind::Card.as_str().into()],
            ..NodeQuery::default()
        })
        .try_collect()
        .await
        .expect("card rows");
    let writes: Vec<EmbeddingWrite> = rows
        .iter()
        .filter_map(|row| {
            let node = head.node(&row.core.id).ok()?;
            node.column.as_ref()?;
            let text = format!(
                "{}\n\n{}",
                node.title.as_deref().unwrap_or_default(),
                node.body
            );
            Some(EmbeddingWrite {
                node_id: row.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: row.version.snapshot_start,
                expected_content_fingerprint: row.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(bag_of_words_vector(&text, DIM as usize)),
            })
        })
        .collect();
    assert_eq!(writes.len(), CARDS, "every card's text");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    hylla_search::vector::apply_embedding_outcomes(
        vectors.graph().storage().as_ref(),
        &scope,
        writes,
    )
    .await
    .expect("the cards' vectors");

    let text = "how do we keep the board search under its deadline when a card body of \
                ordinary length holds a sentence or two about the work"
        .to_owned();
    let mut weights_declared = hylla_config::Cascade::new();
    weights_declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
    let range = hylla_config::resolve_weights_config(&weights_declared).expect("weights resolve");
    let weights = MixedWeights {
        keyword: UnitWeight::new(0.4).expect("unit"),
        vector: UnitWeight::new(0.6).expect("unit"),
        base_scale: range.base_scale.value,
        relevance_half_saturation: range.relevance_half_saturation.value,
    };
    let mut read: BTreeMap<&str, (SearchRows, usize, usize)> = BTreeMap::new();
    for (name, query) in [
        ("keyword", BoardQuery::Keyword(text.clone())),
        ("vector", BoardQuery::Vector(text.clone())),
        (
            "mixed",
            BoardQuery::Mixed {
                text: text.clone(),
                weights,
            },
        ),
    ] {
        let req = BoardSearch {
            query: Some(query),
            limit: NonZeroUsize::new(20),
            ..BoardSearch::default()
        };
        let steps = SearchSteps::default();
        let page = work
            .search_board_timed(&req, Some(&vectors), Some(&board.settings), &steps)
            .await
            .expect("search");
        let rows = steps.rows();
        println!(
            "{name}: matched {}, board rows {}, {steps}",
            page.matched.known(),
            page.report.board_rows_read
        );
        assert_eq!(
            page.report.not_embedded_yet, 0,
            "every card holds its vector"
        );
        assert_eq!(
            rows.narrow + rows.keyword + rows.meaning + rows.page,
            page.report.board_rows_read,
            "{name}: the parts' rows are every row the search read"
        );
        read.insert(
            name,
            (rows, page.matched.known(), page.report.board_rows_read),
        );
    }
    let (mixed, matched, _) = read["mixed"];
    assert!(
        matched > CARDS / 2,
        "the sentence matches most cards: {matched}"
    );
    assert!(mixed.keyword > 0 && mixed.meaning > 0, "{mixed:?}");
    assert_eq!(
        mixed.meaning, read["vector"].0.meaning,
        "the meaning part reads alike in a mixed search"
    );
    assert_eq!(mixed.narrow, read["vector"].0.narrow, "the same board");
    let measured: Vec<(&str, [usize; 6])> = read
        .iter()
        .map(|(name, (rows, matched, _))| {
            (
                *name,
                [
                    rows.narrow,
                    rows.keyword,
                    rows.meaning,
                    rows.page,
                    rows.keyword_hits,
                    *matched,
                ],
            )
        })
        .collect();
    assert_eq!(
        measured,
        LONG_SENTENCE_READS.to_vec(),
        "the rows each part reads moved; the new counts, ready to paste:\n\
         const LONG_SENTENCE_READS: [(&str, [usize; 6]); 3] = {measured:?};"
    );
}

/// What each mode's search for the long sentence reads on 8,000 cards, by
/// mode: rows of the narrow read, the keyword part, the meaning part and the
/// page read, then keyword index hits and the cards matched.
const LONG_SENTENCE_READS: [(&str, [usize; 6]); 3] = [
    ("keyword", [8_000, 6_522, 0, 60, 14_322, 8_000]),
    ("mixed", [8_000, 24_140, 24_000, 60, 32_000, 8_000]),
    ("vector", [8_000, 0, 24_000, 80, 0, 8_000]),
];
