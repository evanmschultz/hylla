//! Every piece of board text the board writes waits in the embedding queue,
//! once, at its open version, in both board file formats: a card, a comment,
//! a question, an answer and an outcome. A move's change line, a draft and an
//! edit's closed version never wait. Real `work.db` files on a temp folder,
//! written through the public board API.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, NodeId, Scope, Snapshot};
use hylla_storage::Storage;
use hylla_storage_sqlite::{SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_test_support::rows::{closed_sql, open_sql};
use hylla_work::{
    Author, DeclaredColumns, DraftTarget, DraftText, NewCard, NewQuestion, NewWorkNode,
    WorkEdgeKind, WorkGraph, WorkLimits, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "doing"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"))
}

/// A second handle on the board's file, as the embedding worker will hold.
async fn file_of(path: &Utf8Path) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work)
        .await
        .expect("open");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("contention");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store
}

/// Every waiting row of the board, as node id to version.
async fn queue(file: &SqliteStorage) -> BTreeMap<NodeId, i64> {
    let page = file
        .board_embed_queue_page(&scope(), i64::MAX, 1_000)
        .await
        .expect("page");
    let rows: BTreeMap<NodeId, i64> = page
        .iter()
        .map(|row| (row.node_id.clone(), row.snapshot_start.value()))
        .collect();
    assert_eq!(rows.len(), page.len(), "one row per node: {page:?}");
    let counts = file
        .board_embed_queue_counts(&scope())
        .await
        .expect("counts");
    assert_eq!(
        counts.waiting,
        u64::try_from(page.len()).expect("fits"),
        "{counts:?}"
    );
    rows
}

/// The version of `id` open now, read raw.
fn open_version(path: &Utf8Path, id: &NodeId) -> i64 {
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row(
            &format!(
                "SELECT snapshot_start FROM nodes WHERE node_id = ?1 AND {open}",
                open = open_sql("")
            ),
            [id.as_str()],
            |row| row.get(0),
        )
        .expect("open version")
}

const QUEUE_TRIGGERS: [&str; 3] = [
    "board_embed_queue_ai",
    "board_embed_queue_ad",
    "board_embed_queue_au",
];
const WARM_UP_WRITES: usize = 30;
const TIMED_WRITES: usize = 400;

/// A raw connection on the board file that waits for the store's lock.
fn raw(path: &Utf8Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .expect("busy timeout");
    conn
}

fn queue_triggers_present(path: &Utf8Path) -> i64 {
    raw(path)
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name IN (?1, ?2, ?3)",
            QUEUE_TRIGGERS,
            |row| row.get(0),
        )
        .expect("trigger count")
}

fn queue_rows(path: &Utf8Path) -> i64 {
    raw(path)
        .query_row("SELECT count(*) FROM board_embed_queue", [], |row| {
            row.get(0)
        })
        .expect("queue rows")
}

/// Writes one card, then the warm-up and timed comments on it, and returns
/// each timed write's wall time. With `drop_triggers`, the queue's triggers
/// are dropped after the handle is open, so its open cannot remake them.
async fn timed_comment_writes(path: &Utf8Path, drop_triggers: bool) -> Vec<std::time::Duration> {
    let work = WorkGraph::open_at(path, &cascade())
        .await
        .expect("open work graph");
    if drop_triggers {
        let conn = raw(path);
        for name in QUEUE_TRIGGERS {
            conn.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}"))
                .expect("drop trigger");
        }
        assert_eq!(queue_triggers_present(path), 0, "control: triggers dropped");
        assert_eq!(queue_rows(path), 0, "control: nothing queued yet");
    }
    let card = one_card(&work).await;
    let mut times = Vec::with_capacity(TIMED_WRITES);
    for i in 0..WARM_UP_WRITES + TIMED_WRITES {
        let start = std::time::Instant::now();
        one_comment(&work, &card, i).await;
        if i >= WARM_UP_WRITES {
            times.push(start.elapsed());
        }
    }
    times
}

async fn one_card(work: &WorkGraph) -> NodeId {
    work.create_card(
        NewCard {
            key: "card".to_owned(),
            author: orch(),
            title: "a card".to_owned(),
            column: "todo".to_owned(),
            body: "its text".to_owned(),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card")
    .id
}

async fn one_comment(work: &WorkGraph, card: &NodeId, i: usize) {
    let key = format!("comment-{i}");
    let comment = NewWorkNode {
        kind: WorkNodeKind::Comment,
        body: format!("the {key}"),
        key,
        author: orch(),
        to: Vec::new(),
    };
    work.create(comment, &[(WorkEdgeKind::On, card.clone())])
        .await
        .expect("comment");
}

/// `(rows in nodes, rows with a snapshot_end)`, read raw.
fn node_rows(path: &Utf8Path) -> (i64, i64) {
    raw(path)
        .query_row(
            &format!(
                "SELECT count(*), count(*) FILTER (WHERE {closed}) FROM nodes",
                closed = closed_sql("")
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("node rows")
}

/// How many `nodes` rows one comment write inserts and how many it closes,
/// after one warm-up comment on a fresh board.
async fn comment_write_shape(path: &Utf8Path) -> (i64, i64) {
    let work = WorkGraph::open_at(path, &cascade())
        .await
        .expect("open work graph");
    let card = one_card(&work).await;
    one_comment(&work, &card, 0).await;
    let (rows, closed) = node_rows(path);
    one_comment(&work, &card, 1).await;
    let (rows_after, closed_after) = node_rows(path);
    (rows_after - rows, closed_after - closed)
}

fn fresh_board(format: BoardFormat) -> (tempfile::TempDir, Utf8PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    (dir, path)
}

/// The `p`th percentile of sorted `times`, in microseconds.
fn percentile_us(times: &[std::time::Duration], p: usize) -> u128 {
    let index = (times.len() * p).div_ceil(100).saturating_sub(1);
    times[index].as_micros()
}

/// Measures what the queue's triggers add to a comment write, in both
/// formats. Four rounds alternate with and without triggers, each on a fresh
/// board, so drift on the machine falls on both sides. It prints the times
/// and asserts only row counts, so machine load cannot fail it.
#[tokio::test]
async fn the_queue_adds_this_much_to_a_write() {
    for format in BOARD_FORMATS {
        let (_dir, path) = fresh_board(format);
        let (inserted, closed) = comment_write_shape(&path).await;
        println!(
            "QUEUE-WRITE-SHAPE format={format:?} nodes_inserted={inserted} nodes_closed={closed}"
        );

        for (round, triggers) in [(1, true), (2, false), (3, true), (4, false)] {
            let (_dir, path) = fresh_board(format);
            let mut times = timed_comment_writes(&path, !triggers).await;
            if triggers {
                assert_eq!(
                    queue_rows(&path),
                    i64::try_from(1 + WARM_UP_WRITES + TIMED_WRITES).expect("fits"),
                    "{format:?} round {round}: the card and every comment wait"
                );
            } else {
                assert_eq!(
                    queue_triggers_present(&path),
                    0,
                    "{format:?} round {round}: the triggers came back during the writes, so the measurement is void"
                );
                assert_eq!(
                    queue_rows(&path),
                    0,
                    "{format:?} round {round}: rows were queued without triggers, so the measurement is void"
                );
            }
            times.sort_unstable();
            println!(
                "QUEUE-WRITE-COST format={format:?} round={round} triggers={} median_us={} p95_us={} total_ms={}",
                if triggers { "on" } else { "off" },
                percentile_us(&times, 50),
                percentile_us(&times, 95),
                times.iter().sum::<std::time::Duration>().as_millis(),
            );
        }
    }
}

use crate::seeded_board;

/// The size of the developer's own board.
const BIG_BOARD_CARDS: usize = 3_500;

fn due_index_present(path: &Utf8Path) -> i64 {
    raw(path)
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_board_embed_queue_due'",
            [],
            |row| row.get(0),
        )
        .expect("index count")
}

/// [`timed_comment_writes`] on a board already open.
async fn timed_writes_on(
    work: &WorkGraph,
    path: &Utf8Path,
    drop_triggers: bool,
) -> Vec<std::time::Duration> {
    if drop_triggers {
        let conn = raw(path);
        for name in QUEUE_TRIGGERS {
            conn.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}"))
                .expect("drop trigger");
        }
        assert_eq!(queue_triggers_present(path), 0, "control: triggers dropped");
    }
    let card = one_card(work).await;
    let mut times = Vec::with_capacity(TIMED_WRITES);
    for i in 0..WARM_UP_WRITES + TIMED_WRITES {
        let start = std::time::Instant::now();
        one_comment(work, &card, i).await;
        if i >= WARM_UP_WRITES {
            times.push(start.elapsed());
        }
    }
    times
}

/// [`the_queue_adds_this_much_to_a_write`] on a board of the developer's
/// size, every card with comments, the due index in place. Each round seeds
/// its own board. It prints the times and asserts only row counts.
#[tokio::test]
async fn the_queue_adds_this_much_to_a_write_on_a_board_his_size() {
    let shape = seeded_board::BoardShape {
        columns: vec![("backlog".to_owned(), BIG_BOARD_CARDS)],
        plain_comments: 2,
        addressed_comments: 0,
    };
    for (round, triggers) in [(1, true), (2, false), (3, true), (4, false)] {
        let board = seeded_board::seed_in_bulk(&shape).await;
        assert_eq!(due_index_present(&board.path), 1, "the due index is there");
        let before = queue_rows(&board.path);
        assert!(
            before >= i64::try_from(BIG_BOARD_CARDS).expect("fits"),
            "the seeded text waits: {before}"
        );
        let mut times = timed_writes_on(&board.work, &board.path, !triggers).await;
        let added = queue_rows(&board.path) - before;
        if triggers {
            assert_eq!(
                added,
                i64::try_from(1 + WARM_UP_WRITES + TIMED_WRITES).expect("fits"),
                "round {round}: the card and every comment wait"
            );
        } else {
            assert_eq!(
                queue_triggers_present(&board.path),
                0,
                "round {round}: the triggers came back during the writes, so the measurement is void"
            );
            assert_eq!(
                added, 0,
                "round {round}: rows were queued without triggers, so the measurement is void"
            );
        }
        times.sort_unstable();
        println!(
            "QUEUE-WRITE-COST format={:?} cards={BIG_BOARD_CARDS} round={round} triggers={} median_us={} p95_us={} total_ms={}",
            board.work.format(),
            if triggers { "on" } else { "off" },
            percentile_us(&times, 50),
            percentile_us(&times, 95),
            times.iter().sum::<std::time::Duration>().as_millis(),
        );
    }
}

#[tokio::test]
async fn each_board_text_waits_once_and_moves_drafts_and_old_versions_do_not() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        prepare_board_file(path.as_std_path(), format).expect("board file");
        let work = WorkGraph::open_at(&path, &cascade())
            .await
            .expect("open work graph");
        assert_eq!(work.format(), format, "control: the format");
        let limits = WorkLimits::resolve(&cascade()).expect("limits");
        let file = file_of(&path).await;

        let card = work
            .create_card(
                NewCard {
                    key: "card".to_owned(),
                    author: orch(),
                    title: "a card".to_owned(),
                    column: "todo".to_owned(),
                    body: "its text".to_owned(),
                    to: Vec::new(),
                },
                &columns(),
            )
            .await
            .expect("card");
        let entry = |kind, key: &str| NewWorkNode {
            kind,
            key: key.to_owned(),
            author: orch(),
            body: format!("the {key}"),
            to: Vec::new(),
        };
        let comment = work
            .create(
                entry(WorkNodeKind::Comment, "comment"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("comment");
        let question = work
            .ask(
                &card.id,
                NewQuestion {
                    key: "question".to_owned(),
                    author: orch(),
                    title: "a question".to_owned(),
                    body: "why?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits,
                &[],
            )
            .await
            .expect("question");
        let answer = work
            .answer(&question, orch(), "because")
            .await
            .expect("answer");
        let outcome = work
            .create(
                entry(WorkNodeKind::Outcome, "outcome"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("outcome");
        let written = [&card, &comment, &question, &answer, &outcome];
        let expected: BTreeMap<NodeId, i64> = written
            .iter()
            .map(|node| (node.id.clone(), open_version(&path, &node.id)))
            .collect();
        assert_eq!(queue(&file).await, expected, "{format:?}: one row each");

        let card = work
            .move_card(&card, orch(), "doing", &columns())
            .await
            .expect("move");
        let moved = queue(&file).await;
        assert_eq!(
            moved.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>(),
            "{format:?}: a move queues no change line"
        );

        let target = DraftTarget::Comment {
            card: card.id.clone(),
        };
        let text = DraftText {
            text: "not sent yet".to_owned(),
            to: Vec::new(),
            links: Vec::new(),
        };
        work.draft_save(&target, text, None, &limits)
            .await
            .expect("draft");
        assert_eq!(queue(&file).await, moved, "{format:?}: a draft never waits");

        let card = work
            .revise(&card, orch(), "its new text")
            .await
            .expect("edit");
        let edited = queue(&file).await;
        let mut wanted = moved.clone();
        wanted.insert(card.id.clone(), open_version(&path, &card.id));
        assert_ne!(
            wanted.get(&card.id),
            moved.get(&card.id),
            "control: the edit opened a new version"
        );
        assert_eq!(
            edited, wanted,
            "{format:?}: the edited card waits once, at its new version"
        );
        assert!(
            edited
                .values()
                .all(|version| *version % Snapshot::SCALE == 0),
            "control: committed versions"
        );
    }
}
