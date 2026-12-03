//! What the queue's release adds after a move or an answer on a board of real
//! size. Most of them touch no work, so that release must not pay for the board:
//! real SQLite file, real moves, and the adapter's own read counters.
//!
//! This limits the release and each queue read. A move and a settings catch-up each
//! load a whole head of their own, which nothing here limits; elapsed time and bytes
//! are printed for a person to read and fail nothing.
//!
//! The byte counter covers the whole process, so this file keeps to its own test
//! binary, and a run of its tests one to a process keeps their bytes apart.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_settings::{BoardAliases, BoardNames, QueueStateMeans, SettingsDb, shipped_board_queue};
use hylla_work::{
    AssignmentSet, Author, Board, HoleEvidence, NewCard, NewQuestion, NewWorkNode, QueueRules,
    Reader, Sight, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind, board_columns,
    board_settled,
};

const CARDS: usize = 1_500;
const COMMENTS: usize = 26_561;
/// Each on its own card, and none on what this file moves or asks on.
const ASSIGNMENTS: usize = 200;
/// A move's own write leaves a line and a card version for the next read, so two
/// moves on one board differ by a few rows that are nothing to do with the queue.
const ROWS_ONE_MOVE_LEAVES: u64 = 8;

#[cfg(target_os = "macos")]
fn logical_bytes_written() -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` is a live buffer of exactly the struct this flavor fills, the
    // call takes it typed as `rusage_info_t *`, and it is read only after success.
    let info = unsafe {
        let status = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast::<libc::rusage_info_t>(),
        );
        assert_eq!(status, 0, "proc_pid_rusage refused");
        info.assume_init()
    };
    Some(info.ri_logical_writes)
}

#[cfg(target_os = "linux")]
fn logical_bytes_written() -> Option<u64> {
    let io = std::fs::read_to_string("/proc/self/io").expect("read /proc/self/io");
    Some(
        io.lines()
            .find_map(|line| line.strip_prefix("wchar: "))
            .expect("/proc/self/io has wchar")
            .parse()
            .expect("wchar is a number"),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn logical_bytes_written() -> Option<u64> {
    None
}

/// The counters before one measured step.
struct Before {
    started: Instant,
    payload_rows: u64,
    marks: u64,
    bytes: Option<u64>,
}

/// What one measured step cost.
#[derive(Debug)]
struct Cost {
    elapsed: Duration,
    /// Rows the adapter read with their content.
    payload_rows: u64,
    /// `head` reads its mark first, so this is zero only when no head was loaded.
    marks: u64,
    /// `None` on a platform with no per-process counter.
    bytes: Option<u64>,
}

fn before(work: &WorkGraph) -> Before {
    Before {
        started: Instant::now(),
        payload_rows: work.reader_payload_row_count().expect("the file's counter"),
        marks: work
            .reader_high_water_query_count()
            .expect("the file's counter"),
        bytes: logical_bytes_written(),
    }
}

fn since(start: Before, work: &WorkGraph) -> Cost {
    Cost {
        elapsed: start.started.elapsed(),
        payload_rows: work.reader_payload_row_count().expect("the file's counter")
            - start.payload_rows,
        marks: work
            .reader_high_water_query_count()
            .expect("the file's counter")
            - start.marks,
        bytes: logical_bytes_written()
            .zip(start.bytes)
            .map(|(now, was)| now - was),
    }
}

/// An assignment's key as the board writes it for a card's one duty.
fn duty_key(card: &NodeId) -> String {
    let part = card
        .as_str()
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('.', "%2E");
    format!("{part}.")
}

/// A copy of `template` under its own id and uuid, open at the fixture's write.
fn cloned(
    template: &Node,
    artifact: &ArtifactRef,
    kind: &str,
    key: &str,
    uuid: String,
    at: Snapshot,
    change: impl FnOnce(&mut serde_json::Value),
) -> Node {
    let mut row = template.clone();
    row.core.id = NodeIdBuilder::new(artifact)
        .segment(kind)
        .segment(key.to_owned())
        .build();
    row.core.name = key.into();
    row.version = SnapshotWindow::open(at);
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("template")).expect("json");
    payload["uuid"] = serde_json::json!(uuid);
    change(&mut payload);
    row.core.content = Some(payload.to_string());
    row
}

struct Fixture {
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
    /// Carries the one assignment written through the real route.
    with_work: WorkNode,
    /// Touched by no assignment.
    free: [WorkNode; 3],
    _dir: tempfile::TempDir,
}

/// Bulk rows come through the adapter's real `apply`, cloned from rows real writes
/// made, because tens of thousands of single writes would outlast the suite's
/// per-test timeout.
#[allow(clippy::too_many_lines)]
async fn board_of_real_size() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    let declared = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let writer = Author::new("writer").expect("author");
    let card_in = |key: &str, column: &str| NewCard {
        key: key.to_owned(),
        author: writer.clone(),
        title: key.to_owned(),
        column: column.to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let with_work = work
        .create_card(card_in("with-work", "backlog"), &declared)
        .await
        .expect("card");
    let mut free = Vec::new();
    for key in ["free-one", "free-two", "free-three"] {
        free.push(
            work.create_card(card_in(key, "ready"), &declared)
                .await
                .expect("card"),
        );
    }
    let free: [WorkNode; 3] = free.try_into().expect("three cards");
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "template".to_owned(),
                author: writer.clone(),
                body: "a comment of ordinary length".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, with_work.id.clone())],
        )
        .await
        .expect("template comment");
    let mut quiet = shipped_board_queue().expect("the seed");
    quiet.triggers.clear();
    let queued = quiet.states[0].name.clone();
    let names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::new(),
        },
        Vec::new(),
    );
    let columns = board_columns(&settings).await.expect("columns");
    let settled = board_settled(&settings).await.expect("settled");
    let assignment = work
        .assignment_set(
            AssignmentSet {
                card: with_work.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some("b-one".to_owned()),
                rank: Some(1),
                state: queued,
                blocked_by: Vec::new(),
                scope: "the scope".to_owned(),
                author: Author::new("orch").expect("author"),
            },
            None,
            QueueRules {
                queue: &quiet,
                sight: &Sight::new(Reader::Agent, BTreeSet::new()),
                names: &names,
                columns: &columns,
                settled: &settled,
            },
            &["b-one".to_owned()],
            &limits,
        )
        .await
        .expect("template assignment");

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let read = async |id: &NodeId| work.storage().get_node(&scope, id).await.expect("template");
    let card_row = read(&with_work.id).await;
    let comment_row = read(&comment.id).await;
    let assignment_row = read(&assignment.id).await;
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    let on = |from: NodeId, to: NodeId| Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("on".into()),
        scope: scope.clone(),
        algo_provenance: "fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(at),
        span: None,
    };
    let mut serial = 0_u64;
    let mut uuid = move || {
        serial += 1;
        format!("00000000-0000-4000-8000-{serial:012x}")
    };

    let mut rows = Vec::with_capacity(CARDS + COMMENTS + ASSIGNMENTS);
    let mut edges = Vec::with_capacity(COMMENTS);
    let mut cards = Vec::with_capacity(CARDS);
    for index in 0..CARDS {
        let row = cloned(
            &card_row,
            &artifact,
            "card",
            &format!("bulk-{index:06}"),
            uuid(),
            at,
            |payload| payload["column"] = serde_json::json!("backlog"),
        );
        cards.push(row.core.id.clone());
        rows.push(row);
    }
    for index in 0..COMMENTS {
        let row = cloned(
            &comment_row,
            &artifact,
            "comment",
            &format!("bulk-{index:06}"),
            uuid(),
            at,
            |_| {},
        );
        edges.push(on(row.core.id.clone(), cards[index % cards.len()].clone()));
        rows.push(row);
    }
    for card in cards.iter().take(ASSIGNMENTS) {
        rows.push(cloned(
            &assignment_row,
            &artifact,
            "assignment",
            &duty_key(card),
            uuid(),
            at,
            |payload| payload["assignment"]["card"] = serde_json::json!(card.as_str()),
        ));
    }
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: rows,
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("board fixture");

    // A first selection backfills the board's projections, a real write that is
    // not what this file measures.
    work.recipient_ids_at(&["orch".to_owned()], work.high_water().await.expect("pin"))
        .await
        .expect("settling selection");
    Fixture {
        work,
        settings,
        limits,
        with_work,
        free,
        _dir: dir,
    }
}

/// One move's bytes against the next can differ for reasons outside the queue, a
/// log checkpoint for one, so a single pair says nothing. Three moves on each side,
/// in a stated order, tell a cost that repeats from one that lands once. Prints
/// only: the figures are read by a person until a limit is ruled.
#[tokio::test]
async fn moves_with_and_without_a_queue_print_their_bytes_in_order() {
    let Fixture {
        work,
        settings,
        free: [first, second, third],
        _dir,
        ..
    } = board_of_real_size().await;
    let by = Author::new("writer").expect("author");
    let board = Board::new(&work, &settings);
    let declared = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let mut after = Vec::new();
    for key in ["after-one", "after-two", "after-three"] {
        let card = NewCard {
            key: key.to_owned(),
            author: by.clone(),
            title: key.to_owned(),
            column: "ready".to_owned(),
            body: "body".to_owned(),
            to: Vec::new(),
        };
        after.push(work.create_card(card, &declared).await.expect("card"));
    }

    for (n, card) in [first, second, third].iter().enumerate() {
        let start = before(&work);
        board
            .place_outcome(card, &by, "done", None)
            .await
            .expect("moved");
        let cost = since(start, &work);
        eprintln!("series queue=absent move={n} {cost:?}");
    }
    settings.seed_default_board_queue().await.expect("seeded");
    for (n, card) in after.iter().enumerate() {
        let start = before(&work);
        board
            .place_outcome(card, &by, "done", None)
            .await
            .expect("moved");
        let cost = since(start, &work);
        eprintln!("series queue=declared move={n} {cost:?}");
    }
}

/// The release after a move or an answer touching no work reads the assignment
/// rows and nothing else, and writes nothing, on a board of real size. What a real
/// hit costs is the control: a counter that stood still would pass every limit here.
#[tokio::test]
async fn a_release_touching_no_work_never_loads_the_board() {
    let Fixture {
        work,
        settings,
        limits,
        with_work,
        free: [first, second, third],
        _dir,
    } = board_of_real_size().await;
    let by = Author::new("writer").expect("author");
    let board = Board::new(&work, &settings);
    let assignment_rows = ASSIGNMENTS as u64 + 1;

    let start = before(&work);
    let moved = board.place_outcome(&first, &by, "done", None).await;
    let absent = since(start, &work);
    assert!(moved.expect("moved").changed, "the move must land");

    settings.seed_default_board_queue().await.expect("seeded");
    let start = before(&work);
    let moved = board.place_outcome(&second, &by, "done", None).await;
    let declared = since(start, &work);
    let moved = moved.expect("moved");
    assert!(moved.changed, "the move must land");
    assert_eq!(moved.queue_push_failed, None);
    eprintln!(
        "move queue=absent elapsed={:?} logical_bytes_written={:?} payload_rows={}",
        absent.elapsed, absent.bytes, absent.payload_rows
    );
    eprintln!(
        "move queue=declared elapsed={:?} logical_bytes_written={:?} payload_rows={}",
        declared.elapsed, declared.bytes, declared.payload_rows
    );
    assert!(
        declared.payload_rows <= absent.payload_rows + assignment_rows + ROWS_ONE_MOVE_LEAVES,
        "the queue added a board's worth of reads to a move: {declared:?} against {absent:?}"
    );

    let mark = work.high_water().await.expect("mark");
    let start = before(&work);
    let pushed = board.release(&moved.card.id, &by).await;
    let push = since(start, &work);
    assert!(pushed.expect("released").is_empty());
    eprintln!("push of a move elapsed={:?} {push:?}", push.elapsed);
    assert_eq!(push.marks, 0, "no head was loaded: {push:?}");
    assert_eq!(push.payload_rows, assignment_rows, "{push:?}");
    assert_eq!(work.high_water().await.expect("mark"), mark, "no write");

    let question = work
        .ask(
            &third.id,
            NewQuestion {
                key: "unrelated".to_owned(),
                author: by.clone(),
                title: "Which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits,
            &[],
        )
        .await
        .expect("asked");
    work.answer(&question, by.clone(), "this")
        .await
        .expect("answered");
    let mark = work.high_water().await.expect("mark");
    let start = before(&work);
    let pushed = board.release(&question.id, &by).await;
    let push = since(start, &work);
    assert!(pushed.expect("released").is_empty());
    eprintln!("push of an answer elapsed={:?} {push:?}", push.elapsed);
    assert_eq!(push.marks, 0, "no head was loaded: {push:?}");
    assert_eq!(push.payload_rows, assignment_rows, "{push:?}");
    assert_eq!(work.high_water().await.expect("mark"), mark, "no write");

    let start = before(&work);
    let pushed = board.release(&with_work.id, &by).await;
    let hit = since(start, &work);
    pushed.expect("released");
    eprintln!(
        "push with work on the card elapsed={:?} {hit:?}",
        hit.elapsed
    );
    assert!(hit.marks >= 1, "a real hit pins its read: {hit:?}");
    assert!(
        hit.payload_rows > assignment_rows,
        "a real hit reads the cards its rows name: {hit:?}"
    );
    assert!(
        hit.payload_rows <= rows_a_queue_read_may_cost(assignment_rows),
        "a real hit stays off the rest of the board: {hit:?}"
    );

    let start = before(&work);
    work.head().await.expect("head");
    let whole = since(start, &work);
    assert!(
        whole.payload_rows >= (CARDS + COMMENTS) as u64,
        "the counter must see a whole board read: {whole:?}"
    );
}

/// The most a queue read may cost: the rows read twice, once to see whether they are
/// touched and once at a mark, one card per row, and the handful a test's own rows name.
fn rows_a_queue_read_may_cost(assignment_rows: u64) -> u64 {
    assignment_rows * 3 + 32
}

/// That bound for the rows standing now, since the test's own writes add rows and a figure
/// taken once would leave each later read less room than the bound means to give. Read
/// before a step's counters start, so it costs that step nothing.
async fn most_with_rows_standing(work: &WorkGraph) -> u64 {
    let rows = work.assignments().await.expect("the rows standing");
    rows_a_queue_read_may_cost(rows.len() as u64)
}

fn printed(read: &str, cost: &Cost) {
    eprintln!(
        "queue read={read} elapsed={:?} payload_rows={} marks={} logical_bytes_written={:?}",
        cost.elapsed, cost.payload_rows, cost.marks, cost.bytes
    );
}

/// What each queue read costs now, beside the whole head each of them once loaded: the
/// head's line is the before, each other line the after. A read writes nothing, and
/// each narrowed read stays off the board's other cards and comments. The holes read
/// keeps its head, so its limit runs the other way, and a narrowing shows up here.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn each_queue_read_prints_its_cost_beside_a_whole_head() {
    let Fixture {
        work,
        settings,
        limits,
        with_work,
        _dir,
        ..
    } = board_of_real_size().await;
    settings.seed_default_board_queue().await.expect("seeded");
    let queue = shipped_board_queue().expect("the seed");
    let columns = board_columns(&settings).await.expect("columns");
    let sight = Sight::of(Reader::Agent, &columns);
    let names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::new(),
        },
        Vec::new(),
    );
    let settled = board_settled(&settings).await.expect("settled");
    let rules = QueueRules {
        queue: &queue,
        sight: &sight,
        names: &names,
        columns: &columns,
        settled: &settled,
    };
    let by = Author::new("orch").expect("author");
    let assignment_rows = ASSIGNMENTS as u64 + 1;
    let whole_board = (CARDS + COMMENTS) as u64;

    let start = before(&work);
    work.head().await.expect("head");
    let head = since(start, &work);
    printed("whole head (the before)", &head);
    assert!(head.payload_rows >= whole_board, "{head:?}");

    let mark = work.high_water().await.expect("mark");
    let most = most_with_rows_standing(&work).await;
    assert_eq!(
        most,
        rows_a_queue_read_may_cost(assignment_rows),
        "control: it counts the rows this board holds"
    );
    let start = before(&work);
    let next = work.queue_next("b-one", rules).await.expect("next");
    let cost = since(start, &work);
    printed("queue_next", &cost);
    assert!(matches!(next, hylla_work::NextWork::Waiting(_)), "{next:?}");
    assert!(cost.payload_rows <= most, "{cost:?}");

    let start = before(&work);
    let page = work
        .queue_rows(Some(rules), None, None)
        .await
        .expect("rows");
    let cost = since(start, &work);
    printed("queue_rows", &cost);
    assert_eq!(page.rows.len() as u64, assignment_rows, "every row is read");
    assert!(cost.payload_rows <= most, "{cost:?}");

    let start = before(&work);
    let available = work.queue_available("b-one", rules).await.expect("free");
    let cost = since(start, &work);
    printed("queue_available with nothing to hand over", &cost);
    assert!(
        matches!(available, hylla_work::NextWork::Waiting(_)),
        "{available:?}"
    );
    assert!(cost.payload_rows <= most, "{cost:?}");

    let start = before(&work);
    work.queue_released(&with_work.id, "orch", rules)
        .await
        .expect("released");
    let cost = since(start, &work);
    printed("queue_released on a hit", &cost);
    assert!(cost.payload_rows <= most, "{cost:?}");

    let start = before(&work);
    work.board_holes(
        Some(rules),
        &by,
        time::OffsetDateTime::now_utc,
        |_, _, _| Ok(HoleEvidence::default()),
    )
    .await
    .expect("holes");
    let cost = since(start, &work);
    printed("board_holes, which keeps its head", &cost);
    assert!(cost.payload_rows >= whole_board, "{cost:?}");

    assert_eq!(work.high_water().await.expect("mark"), mark, "a read wrote");

    let declared = columns.declared().expect("declared");
    let on = work
        .create_card(
            NewCard {
                key: "measured".to_owned(),
                author: by.clone(),
                title: "measured".to_owned(),
                column: queue.eligible_columns[0].clone(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
        .await
        .expect("card");
    let most = most_with_rows_standing(&work).await;
    let start = before(&work);
    let row = work
        .assignment_set(
            AssignmentSet {
                card: on.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some("b-two".to_owned()),
                rank: Some(1),
                state: queue.states[0].name.clone(),
                blocked_by: Vec::new(),
                scope: "the scope".to_owned(),
                author: by.clone(),
            },
            None,
            rules,
            &["b-two".to_owned()],
            &limits,
        )
        .await
        .expect("set");
    let cost = since(start, &work);
    printed("assignment_set, a write", &cost);
    assert!(cost.payload_rows <= most, "{cost:?}");

    let running = queue
        .states
        .iter()
        .find(|state| state.means == QueueStateMeans::Active)
        .expect("declared");
    let most = most_with_rows_standing(&work).await;
    let start = before(&work);
    work.assignment_report(
        "b-two",
        &row.id,
        row.version,
        &running.name,
        None,
        rules,
        &limits,
    )
    .await
    .expect("reported");
    let cost = since(start, &work);
    printed("assignment_report, a write", &cost);
    assert!(cost.payload_rows <= most, "{cost:?}");

    let event = row
        .record
        .offer
        .as_ref()
        .expect("handed over")
        .event
        .clone();
    let most = most_with_rows_standing(&work).await;
    let start = before(&work);
    let said = work.queue_event(&event, &sight).await.expect("event");
    let cost = since(start, &work);
    printed("queue_event, reading its source's sight", &cost);
    assert!(said.source.is_some(), "it read the view: {said:?}");
    assert!(cost.payload_rows <= most, "{cost:?}");

    // A look that really hands over: its first read, its pinned read and its write.
    let mut quiet = queue.clone();
    quiet.triggers.clear();
    let owed_on = work
        .create_card(
            NewCard {
                key: "owed".to_owned(),
                author: by.clone(),
                title: "owed".to_owned(),
                column: queue.eligible_columns[0].clone(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
        .await
        .expect("card");
    work.assignment_set(
        AssignmentSet {
            card: owed_on.id.clone(),
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: Some("b-three".to_owned()),
            rank: Some(1),
            state: queue.states[0].name.clone(),
            blocked_by: Vec::new(),
            scope: "the scope".to_owned(),
            author: by.clone(),
        },
        None,
        QueueRules {
            queue: &quiet,
            ..rules
        },
        &["b-three".to_owned()],
        &limits,
    )
    .await
    .expect("set with no offer");
    let most = most_with_rows_standing(&work).await;
    let start = before(&work);
    let handed = work.queue_owed_check("b-three", rules).await.expect("look");
    let cost = since(start, &work);
    printed("queue_owed_check, handing over", &cost);
    assert_eq!(
        handed.expect("handed over").record.card,
        owed_on.id,
        "the look wrote"
    );
    assert!(cost.payload_rows <= most, "{cost:?}");

    // A row can stay waiting on a gone card until someone closes it, so each read of it
    // must stay off the other cards' history. That history alone is over the bound.
    let gone_on = work
        .create_card(
            NewCard {
                key: "gone".to_owned(),
                author: by.clone(),
                title: "gone".to_owned(),
                column: queue.eligible_columns[0].clone(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
        .await
        .expect("card");
    work.assignment_set(
        AssignmentSet {
            card: gone_on.id.clone(),
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: Some("b-four".to_owned()),
            rank: Some(1),
            state: queue.states[0].name.clone(),
            blocked_by: Vec::new(),
            scope: "the scope".to_owned(),
            author: by.clone(),
        },
        None,
        QueueRules {
            queue: &quiet,
            ..rules
        },
        &["b-four".to_owned()],
        &limits,
    )
    .await
    .expect("set with no offer");
    work.delete_card(&gone_on).await.expect("deleted");

    let most = most_with_rows_standing(&work).await;
    assert!(CARDS as u64 > most, "the bound must be able to catch it");
    let start = before(&work);
    let next = work.queue_next("b-four", rules).await.expect("next");
    let cost = since(start, &work);
    printed("queue_next, its row waiting on a gone card", &cost);
    assert!(
        matches!(&next, hylla_work::NextWork::Waiting(rows)
            if rows.iter().any(|(row, _)| row.record.card == gone_on.id)),
        "control: it read the row on the gone card: {next:?}"
    );
    assert!(cost.payload_rows <= most, "{cost:?}");

    let start = before(&work);
    let page = work
        .queue_rows(Some(rules), None, None)
        .await
        .expect("rows");
    let cost = since(start, &work);
    printed("queue_rows, one row on a gone card", &cost);
    assert!(
        page.rows.iter().any(|row| !row.card_on_board),
        "control: a row on the gone card was read"
    );
    assert!(cost.payload_rows <= most, "{cost:?}");

    let start = before(&work);
    let place = work.gone_card_place(&gone_on.id).await.expect("place");
    let cost = since(start, &work);
    printed("gone_card_place", &cost);
    assert!(place.is_some(), "control: it is gone");
    assert!(cost.payload_rows <= most, "{cost:?}");
}

/// A move that speaks for a session with no work on the card reads no more than a move
/// that speaks for no one: the finish looks at the card's own duties, and only after the
/// column says it releases.
/// Red: in `finish_on_move`, read `queue_view` before the card's own duties.
#[tokio::test]
async fn a_move_speaking_for_a_session_with_no_work_there_reads_no_more() {
    let Fixture {
        work,
        settings,
        free: [first, second, third],
        _dir,
        ..
    } = board_of_real_size().await;
    settings.seed_default_board_queue().await.expect("seeded");
    let by = Author::new("writer").expect("author");
    let board = Board::new(&work, &settings);

    let start = before(&work);
    board
        .place_outcome_speaking(&first, &by, None, "done", None)
        .await
        .expect("moved");
    let plain = since(start, &work);
    let start = before(&work);
    board
        .place_outcome_speaking(&second, &by, Some(&by), "done", None)
        .await
        .expect("moved");
    let speaking = since(start, &work);
    let start = before(&work);
    board
        .place_outcome_speaking(&third, &by, Some(&by), "backlog", None)
        .await
        .expect("moved");
    let elsewhere = since(start, &work);
    eprintln!("move speaking for no one {plain:?}");
    eprintln!("move speaking for a session with no work there {speaking:?}");
    eprintln!("move speaking for a session, into a column that releases nothing {elsewhere:?}");
    for cost in [&speaking, &elsewhere] {
        assert!(
            cost.payload_rows <= plain.payload_rows + ROWS_ONE_MOVE_LEAVES,
            "{cost:?} against {plain:?}"
        );
    }
}

/// How many cards with work stand under the ticket a move measures.
const UNDER: usize = 40;

/// A ticket's move into Running, with many cards with work under it, reads the edges
/// under it and the queue's rows, never the board: it costs what a queue read may cost
/// beside a plain move, and every card under it moves.
/// Red: in `WorkGraph::enter_on_move`, build the view with `self.head().await?` in place
/// of `self.queue_view(&named).await?`.
#[tokio::test]
async fn a_ticket_s_move_into_running_reads_no_more_than_a_queue_read() {
    let Fixture {
        work,
        settings,
        limits,
        free: [first, ..],
        _dir,
        ..
    } = board_of_real_size().await;
    settings.seed_default_board_queue().await.expect("seeded");
    let queue = shipped_board_queue().expect("the seed");
    let mut quiet = queue.clone();
    quiet.triggers.clear();
    let columns = board_columns(&settings).await.expect("columns");
    let declared = columns.declared().expect("declared");
    let sight = Sight::of(Reader::Agent, &columns);
    let names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::new(),
        },
        Vec::new(),
    );
    let settled = board_settled(&settings).await.expect("settled");
    let by = Author::new("orch").expect("author");
    let board = Board::new(&work, &settings);
    let new_card = |key: &str| NewCard {
        key: key.to_owned(),
        author: by.clone(),
        title: key.to_owned(),
        column: "backlog".to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let ticket = work
        .create_card(new_card("ticket"), &declared)
        .await
        .expect("card");
    for index in 0..UNDER {
        let under = work
            .create_card_referencing(
                new_card(&format!("under-{index:03}")),
                &declared,
                &limits,
                Vec::new(),
                &[],
                Some(&ticket.id),
            )
            .await
            .expect("card");
        let who = format!("b-under-{index:03}");
        work.assignment_set(
            AssignmentSet {
                card: under.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some(who.clone()),
                rank: Some(1),
                state: queue.states[0].name.clone(),
                blocked_by: Vec::new(),
                scope: "the scope".to_owned(),
                author: by.clone(),
            },
            None,
            QueueRules {
                queue: &quiet,
                sight: &sight,
                names: &names,
                columns: &columns,
                settled: &settled,
            },
            &[who],
            &limits,
        )
        .await
        .expect("set with no offer");
    }

    let start = before(&work);
    board
        .place_outcome(&first, &by, "running", None)
        .await
        .expect("moved");
    let plain = since(start, &work);
    let most = most_with_rows_standing(&work).await;
    let start = before(&work);
    let moved = board
        .place_outcome(&ticket, &by, "running", None)
        .await
        .expect("moved");
    let cost = since(start, &work);
    eprintln!("move of a card with nothing under it {plain:?}");
    eprintln!("move of a ticket with {UNDER} cards under it {cost:?}");
    assert_eq!(moved.queue_push_failed, None);
    assert_eq!(
        moved.entered.len(),
        UNDER,
        "control: every card under it moved"
    );
    assert!(
        cost.payload_rows <= plain.payload_rows + most + ROWS_ONE_MOVE_LEAVES,
        "{cost:?} against {plain:?}"
    );
    assert!(
        cost.payload_rows < (CARDS + COMMENTS) as u64,
        "it stays off the board: {cost:?}"
    );
}
