//! What each bell action leaves in `work.db`, and what the bell's list reads, on
//! each board format, held to budgets set at the measured cost.
//!
//! The budgets are a ratchet, as in `board_size_budget.rs`: a cost above its
//! budget fails, and a cost well below it fails too, asking for the budget to be
//! lowered. Each failure prints the measured budget as Rust, ready to paste.
//! Bytes come from `dbstat` after a full checkpoint; a Legacy file's full-text
//! index is merged into one segment first, so an action is charged for the index
//! entries it writes and never for a merge that happens to land in its batch.
//! Pages are the median of [`BOARDS`] boards; payload and rows are judged on each.

use crate::seeded_board;

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{NewNotice, NoticeKind, NoticeSource, WorkGraph};
use seeded_board::{BoardStats, SEGMENT_TABLES, cascade};
use uuid::Uuid;

/// Actions in each measured batch.
const N: i64 = 50;
/// Boards each write budget is measured on; random keys move pages on any one.
const BOARDS: usize = 3;
const PAYLOAD_TOLERANCE_PERCENT: i64 = 5;
const PAYLOAD_TOLERANCE_BYTES: i64 = 16;
const PAGE_TOLERANCE_PERCENT: i64 = 15;
const PAGE_TOLERANCE_PAGES: i64 = 4;

/// What one bell action may cost on one format. Bytes are per action; rows are
/// per batch of [`N`].
struct NoticeBudget {
    format: BoardFormat,
    action: &'static str,
    /// Pages in use after a full checkpoint, in bytes per action.
    used: i64,
    /// Payload bytes per action, by table with its indexes; a table left out
    /// must not grow.
    payload: &'static [(&'static str, i64)],
    /// Rows per batch, by table, apart from the full-text segments; a table
    /// left out gains none.
    rows: &'static [(&'static str, i64)],
}

const BUDGETS: &[NoticeBudget] = &[
    // A Legacy notice is a graph node: each action writes a node version, its
    // snapshot and, but for a clear, its full-text entry.
    NoticeBudget {
        format: BoardFormat::Legacy,
        action: "add",
        used: 1556,
        payload: &[
            ("artifact_mutation_epochs", 2),
            ("nodes", 868),
            ("nodes_fts", 331),
            ("snapshots", 166),
        ],
        rows: &[
            ("artifact_mutation_epochs", 1),
            ("nodes", 50),
            ("nodes_fts", 50),
            ("nodes_fts_docsize", 50),
            ("snapshots", 50),
        ],
    },
    NoticeBudget {
        format: BoardFormat::Legacy,
        action: "read",
        used: 1228,
        payload: &[("nodes", 787), ("nodes_fts", 278), ("snapshots", 167)],
        rows: &[
            ("nodes", 50),
            ("nodes_fts", 50),
            ("nodes_fts_docsize", 50),
            ("snapshots", 50),
        ],
    },
    NoticeBudget {
        format: BoardFormat::Legacy,
        action: "clear",
        used: 81,
        payload: &[("nodes", -81), ("snapshots", 167)],
        rows: &[("snapshots", 50)],
    },
    // A Compact notice is one row: a read mark rewrites it in place, a clear
    // deletes it.
    NoticeBudget {
        format: BoardFormat::Compact,
        action: "add",
        used: 163,
        payload: &[("work_notices", 110)],
        rows: &[("work_notices", 50)],
    },
    NoticeBudget {
        format: BoardFormat::Compact,
        action: "read",
        used: 0,
        payload: &[],
        rows: &[],
    },
    NoticeBudget {
        format: BoardFormat::Compact,
        action: "clear",
        used: -163,
        payload: &[("work_notices", -110)],
        rows: &[("work_notices", -50)],
    },
];

#[derive(Clone)]
struct Measured {
    used: i64,
    page_size: i64,
    payload: BTreeMap<String, i64>,
    rows: BTreeMap<String, i64>,
}

fn stats(path: &Utf8PathBuf, format: BoardFormat) -> BoardStats {
    match format {
        BoardFormat::Legacy => BoardStats::read_merged(path),
        // A Compact file keeps no full-text index to merge.
        BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
        BoardFormat::Compact => BoardStats::read(path),
    }
}

fn used_bytes(s: &BoardStats) -> i64 {
    (s.page_count - s.freelist_count) * s.page_size
}

fn measured(before: &BoardStats, after: &BoardStats) -> Measured {
    fn changed(
        before: &BTreeMap<String, i64>,
        after: &BTreeMap<String, i64>,
        per: i64,
    ) -> BTreeMap<String, i64> {
        let mut names: Vec<&String> = before.keys().chain(after.keys()).collect();
        names.sort_unstable();
        names.dedup();
        names
            .into_iter()
            .map(|name| {
                let delta =
                    after.get(name).copied().unwrap_or(0) - before.get(name).copied().unwrap_or(0);
                (name.clone(), delta / per)
            })
            .filter(|(_, delta)| *delta != 0)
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
    Measured {
        used: used_bytes(after) - used_bytes(before),
        page_size: after.page_size,
        payload: changed(&payload(before), &payload(after), N),
        rows: changed(&rows(before), &rows(after), 1),
    }
}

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

fn as_rust(format: BoardFormat, action: &str, used: i64, m: &Measured) -> String {
    let list = |items: &BTreeMap<String, i64>| {
        items
            .iter()
            .map(|(t, v)| format!("({t:?}, {v})"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "NoticeBudget {{\n    format: BoardFormat::{format:?},\n    action: {action:?},\n    used: {used},\n    payload: &[{}],\n    rows: &[{}],\n}},",
        list(&m.payload),
        list(&m.rows)
    )
}

fn check(budget: Option<&NoticeBudget>, used: i64, m: &Measured) -> Vec<String> {
    let Some(budget) = budget else {
        return vec!["no budget".to_owned()];
    };
    let mut failures = Vec::new();
    failures.extend(judged(
        "used page bytes, the median of every board",
        used,
        budget.used,
        (budget.used.abs() * PAGE_TOLERANCE_PERCENT / 100)
            .max(PAGE_TOLERANCE_PAGES * m.page_size / N),
    ));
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
        failures.extend(judged(
            &format!("{table} payload bytes"),
            measured,
            allowed,
            allowed.abs() * PAYLOAD_TOLERANCE_PERCENT / 100 + PAYLOAD_TOLERANCE_BYTES,
        ));
    }
    let rows: BTreeMap<String, i64> = budget
        .rows
        .iter()
        .map(|(t, r)| ((*t).to_owned(), *r))
        .collect();
    if m.rows != rows {
        failures.push(format!(
            "rows by table: measured {:?}, budget {rows:?}",
            m.rows
        ));
    }
    failures
}

fn notice() -> NewNotice {
    NewNotice {
        key: Uuid::new_v4(),
        source: NoticeSource::Terminal,
        agent: "claude".to_owned(),
        kind: NoticeKind::Finished,
        tab_id: 3,
        leaf_id: 7,
        session: Some(41),
        shell_pid: Some(9001),
        title: None,
        question_id: None,
        origin: Some("page-a".to_owned()),
        read: false,
    }
}

async fn open(dir: &tempfile::TempDir, format: BoardFormat) -> (Utf8PathBuf, WorkGraph) {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db");
    assert_eq!(work.format(), format);
    (path, work)
}

/// One board's batch of each action: `[add, read, clear]`.
async fn one_board(format: BoardFormat) -> [Measured; 3] {
    let dir = tempfile::tempdir().expect("tempdir");
    let (path, work) = open(&dir, format).await;
    let keys: Vec<Uuid> = (0..N).map(|_| Uuid::new_v4()).collect();
    let start = stats(&path, format);
    for key in &keys {
        work.notice_add(NewNotice {
            key: *key,
            ..notice()
        })
        .await
        .expect("add");
    }
    let added = stats(&path, format);
    for key in &keys {
        assert_eq!(work.notices_read(&[*key]).await.expect("read"), 1);
    }
    let read = stats(&path, format);
    for key in &keys {
        assert_eq!(work.notices_clear(&[*key]).await.expect("clear"), 1);
    }
    let cleared = stats(&path, format);
    assert!(work.notices().await.expect("list").is_empty());
    [
        measured(&start, &added),
        measured(&added, &read),
        measured(&read, &cleared),
    ]
}

/// Each bell action, on each format, stays within its byte and row budget. On
/// a Compact file only the notices table changes: fifty rows after the adds,
/// none after the clears.
#[tokio::test]
async fn each_bell_action_stays_within_its_byte_and_row_budget() {
    let mut failures = Vec::new();
    let mut literals = Vec::new();
    for format in BOARD_FORMATS {
        let mut boards = Vec::new();
        for _ in 0..BOARDS {
            boards.push(one_board(format).await);
        }
        for (index, action) in ["add", "read", "clear"].into_iter().enumerate() {
            let mut used: Vec<i64> = boards.iter().map(|b| b[index].used / N).collect();
            used.sort_unstable();
            let median = used[used.len() / 2];
            let budget = BUDGETS
                .iter()
                .find(|b| b.format == format && b.action == action);
            for board in &boards {
                let m = &board[index];
                println!(
                    "{format:?} {action}: used {} B/action (median {median}), payload {:?} B/action, rows {:?}/batch",
                    m.used / N,
                    m.payload,
                    m.rows
                );
                if format == BoardFormat::Compact {
                    let others: Vec<&String> = m
                        .payload
                        .keys()
                        .chain(m.rows.keys())
                        .filter(|t| t.as_str() != "work_notices")
                        .collect();
                    if !others.is_empty() {
                        failures.push(format!(
                            "{format:?} {action}: a Compact bell write changed {others:?}"
                        ));
                    }
                }
                let found = check(budget, median, m);
                if !found.is_empty() {
                    failures.extend(
                        found
                            .into_iter()
                            .map(|f| format!("{format:?} {action}: {f}")),
                    );
                    literals.push(as_rust(format, action, median, m));
                }
            }
        }
    }
    literals.dedup();
    assert!(
        failures.is_empty(),
        "{failures:#?}\nmeasured:\n{}",
        literals.join("\n")
    );
}

/// The steps one bell list costs SQLite, per live notice, at 500 live and at
/// 6,500 live with 3,000 cleared. A ratchet, as above.
const STEPS_PER_LIVE_NOTICE: &[(BoardFormat, u64)] =
    &[(BoardFormat::Legacy, 28), (BoardFormat::Compact, 16)];
const STEPS_TOLERANCE_PERCENT: u64 = 15;

async fn add_many(work: &WorkGraph, count: usize) -> Vec<Uuid> {
    let mut keys = Vec::with_capacity(count);
    for _ in 0..count {
        let key = Uuid::new_v4();
        work.notice_add(NewNotice { key, ..notice() })
            .await
            .expect("add");
        keys.push(key);
    }
    keys
}

async fn list_steps(work: &WorkGraph, live: usize) -> u64 {
    let before = work.reader_vm_step_count().expect("the file's own reader");
    let listed = work.notices().await.expect("list");
    let steps = work.reader_vm_step_count().expect("the file's own reader") - before;
    assert_eq!(listed.len(), live);
    assert!(steps > 0, "the list's read is counted");
    steps
}

/// The bell's list reads the live notices and nothing a clear left behind: on
/// a Compact file its cost per live notice is the same at 500 as at 6,500 with
/// 3,000 more cleared. No wall clock.
#[tokio::test]
async fn the_bell_list_reads_live_rows_only() {
    let mut failures = Vec::new();
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let (_path, work) = open(&dir, format).await;
        add_many(&work, 500).await;
        let small = list_steps(&work, 500).await;
        let gone = add_many(&work, 3_000).await;
        for chunk in gone.chunks(500) {
            assert_eq!(work.notices_clear(chunk).await.expect("clear"), chunk.len());
        }
        add_many(&work, 6_000).await;
        let large = list_steps(&work, 6_500).await;
        let (small_per, large_per) = (small / 500, large / 6_500);
        println!(
            "{format:?} bell list: {small} steps at 500 live ({small_per}/notice), {large} at 6,500 live and 3,000 cleared ({large_per}/notice)"
        );
        if format == BoardFormat::Compact {
            // Within a tenth: a read that walked the cleared rows would pay
            // for them at the larger size.
            let (lo, hi) = (small_per * 9 / 10, small_per * 11 / 10);
            if !(lo..=hi).contains(&large_per) {
                failures.push(format!(
                    "{format:?}: {large_per} steps a live notice at 6,500 against {small_per} at 500"
                ));
            }
        }
        match STEPS_PER_LIVE_NOTICE.iter().find(|(f, _)| *f == format) {
            Some((_, budget)) => {
                let tolerance = budget * STEPS_TOLERANCE_PERCENT / 100;
                if large_per.abs_diff(*budget) > tolerance {
                    failures.push(format!(
                        "{format:?}: {large_per} steps a live notice, budget {budget} (tolerance {tolerance}): (BoardFormat::{format:?}, {large_per}),"
                    ));
                }
            }
            None => failures.push(format!(
                "{format:?}: no budget: (BoardFormat::{format:?}, {large_per}),"
            )),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
