//! What an agent does next and how it is handed over, on real `work.db` files.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{
    BoardAliases, BoardNames, BoardQueue, BoardSettled, QueueState, QueueStateMeans, QueueTrigger,
    SettingsDb, shipped_board_queue, shipped_board_settled,
};
use hylla_test_support::lock::HeldWriteLock;
use hylla_test_support::rows::{closed_sql, open_sql};
use hylla_work::queue_holes::HoleEvidence;
use hylla_work::{
    Assignment, AssignmentError, AssignmentSet, Author, Board, BoardColumns, DeclaredColumns,
    MoveOutcome, NewCard, NewQuestion, NextWork, QueueEventSource, QueueRules, QueueWait, Reader,
    Sight, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// What one call goes by.
struct Given {
    queue: BoardQueue,
    sight: Sight,
    names: BoardNames,
    columns: BoardColumns,
    settled: BoardSettled,
}

impl Given {
    fn rules(&self) -> QueueRules<'_> {
        QueueRules {
            queue: &self.queue,
            sight: &self.sight,
            names: &self.names,
            columns: &self.columns,
            settled: &self.settled,
        }
    }
}

fn names_of(aliases: &[(&str, &str)]) -> BoardNames {
    BoardNames::new(
        BoardAliases {
            aliases: aliases
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        },
        Vec::new(),
    )
}

/// The shipped queue, with `old-name` an alias of `b-an1`.
fn given() -> Given {
    Given {
        queue: shipped_board_queue().expect("the seed"),
        sight: Sight::new(Reader::Agent, BTreeSet::new()),
        names: names_of(&[("old-name", "b-an1")]),
        columns: board_columns(&BTreeSet::new()),
        settled: shipped_board_settled().expect("the seed"),
    }
}

/// The columns [`columns`] declares, each one in `private` the person's alone.
fn board_columns(private: &BTreeSet<String>) -> BoardColumns {
    BoardColumns::new(COLUMNS, private)
}

/// The shipped queue, declaring no event: a write lands the row alone, which
/// is what a row with no offer looks like whatever left it that way.
fn quiet() -> Given {
    let mut quiet = given();
    quiet.queue.triggers.clear();
    quiet
}

/// The shipped queue, read by an agent for whom `column` is private.
fn hiding(column: &str) -> Given {
    let private = BTreeSet::from([column.to_owned()]);
    Given {
        columns: board_columns(&private),
        sight: Sight::new(Reader::Agent, private),
        ..given()
    }
}

/// Everyone a test assigns to, besides a bound session.
fn known() -> Vec<String> {
    [
        "b-an1", "b-an2", "b-an3", "b-an4", "r0", "r1", "r2", "r3", "r4",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn orch() -> Author {
    Author::new("orch").expect("author")
}

/// Every column a test puts a card in.
const COLUMNS: [&str; 7] = [
    "ready",
    "running",
    "backlog",
    "done",
    "secret",
    "waiting_on_human",
    "deferred",
];

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(COLUMNS).expect("columns")
}

// Box repeated fixture calls so their unoptimized callers do not reserve
// stack space for a full write future at every await site.
fn card_in(work: &WorkGraph, key: &str, column: &str) -> impl Future<Output = WorkNode> {
    Box::pin(async move {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: orch(),
                title: format!("Title of {key}"),
                column: column.to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &columns(),
        )
        .await
        .expect("card")
    })
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    let column = given().queue.eligible_columns[0].clone();
    card_in(work, key, &column).await
}

fn state(means: QueueStateMeans) -> String {
    given()
        .queue
        .states
        .iter()
        .find(|s| s.means == means)
        .expect("declared")
        .name
        .clone()
}

fn waiting() -> String {
    state(QueueStateMeans::Waiting)
}

fn active() -> String {
    state(QueueStateMeans::Active)
}

fn finished() -> String {
    state(QueueStateMeans::Finished)
}

fn held() -> String {
    state(QueueStateMeans::Held)
}

fn set_of(
    on: &NodeId,
    who: Option<&str>,
    rank: Option<u32>,
    state: String,
    blocked_by: Vec<NodeId>,
) -> AssignmentSet {
    AssignmentSet {
        card: on.clone(),
        duty: None,
        owner: Some("orch".to_owned()),
        assignee: who.map(str::to_owned),
        rank,
        state,
        blocked_by,
        scope: "scope".to_owned(),
        author: orch(),
    }
}

/// A first write that hands nothing over.
fn assign(
    work: &WorkGraph,
    on: &WorkNode,
    who: Option<&str>,
    rank: Option<u32>,
    blocked_by: Vec<NodeId>,
) -> impl Future<Output = Assignment> {
    Box::pin(async move {
        work.assignment_set(
            set_of(&on.id, who, rank, waiting(), blocked_by),
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assignment")
    })
}

/// A first write under the shipped queue.
fn assign_live(
    work: &WorkGraph,
    on: &WorkNode,
    who: &str,
    rank: u32,
) -> impl Future<Output = Assignment> {
    Box::pin(async move {
        work.assignment_set(
            set_of(&on.id, Some(who), Some(rank), waiting(), Vec::new()),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assignment")
    })
}

/// A write over `was` under the shipped queue, keeping what it does not name.
fn rewrite(
    work: &WorkGraph,
    was: &Assignment,
    who: Option<&str>,
    state: String,
    blocked_by: Vec<NodeId>,
) -> impl Future<Output = Result<Assignment, AssignmentError>> {
    Box::pin(async move {
        work.assignment_set(
            set_of(&was.record.card, who, was.record.rank, state, blocked_by),
            Some(was.version),
            given().rules(),
            &known(),
            &limits(),
        )
        .await
    })
}

fn report(
    work: &WorkGraph,
    who: &str,
    row: &Assignment,
    state: String,
    note: Option<&str>,
) -> impl Future<Output = Result<Assignment, WorkError>> {
    Box::pin(async move {
        work.assignment_report(
            who,
            &row.id,
            row.version,
            &state,
            note.map(str::to_owned),
            given().rules(),
            &limits(),
        )
        .await
    })
}

async fn start(work: &WorkGraph, who: &str, row: &Assignment) -> Assignment {
    report(work, who, row, active(), None)
        .await
        .expect("started")
}

/// `row` as it stands now.
async fn now(work: &WorkGraph, on: &WorkNode) -> Assignment {
    work.assignment(&on.id, None)
        .await
        .expect("read")
        .expect("there")
}

/// Started then finished, as its assignee would.
async fn finish(work: &WorkGraph, who: &str, row: &Assignment) -> Assignment {
    let started = start(work, who, row).await;
    report(work, who, &started, finished(), None)
        .await
        .expect("finished")
}

async fn next_of(work: &WorkGraph, who: &str) -> NextWork {
    work.queue_next(who, given().rules()).await.expect("next")
}

/// The lines the queue wrote on `on`'s thread, oldest first.
async fn lines(work: &WorkGraph, on: &WorkNode) -> Vec<WorkNode> {
    let writer = given().queue.writes_as;
    let head = work.head().await.expect("head");
    head.sources_into(&on.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| {
            node.kind == WorkNodeKind::Comment
                && node.author.as_str() == writer
                && node.change.is_none()
        })
        .collect()
}

/// Every comment addressed to `who` on `on`'s thread, by whatever name it was written.
async fn told_on(work: &WorkGraph, on: &WorkNode, who: &str) -> Vec<WorkNode> {
    let head = work.head().await.expect("head");
    head.sources_into(&on.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| node.kind == WorkNodeKind::Comment && node.to == [who])
        .collect()
}

/// The event a line's `caused_by` edge names.
async fn event_of(work: &WorkGraph, line: &WorkNode) -> hylla_work::QueueEvent {
    let head = work.head().await.expect("head");
    let edges = head.edges_from(&line.id).expect("edges");
    let caused: Vec<&hylla_work::WorkEdge> = edges
        .iter()
        .filter(|e| e.kind == WorkEdgeKind::CausedBy)
        .collect();
    assert_eq!(caused.len(), 1, "one cause: {edges:?}");
    work.queue_event(&caused[0].to, &given().sight)
        .await
        .expect("an event")
}

/// Every line saying a row stopped, on any card and by whatever name the queue wrote it.
async fn stop_lines(work: &WorkGraph) -> Vec<WorkNode> {
    let head = work.head().await.expect("head");
    head.ids_of(WorkNodeKind::Comment)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| node.body.starts_with("Stop work on"))
        .collect()
}

/// A row on `key`'s card that `who` started, with no line ever sent about it.
async fn started_on(work: &WorkGraph, key: &str, who: &str) -> (WorkNode, Assignment) {
    let on = card(work, key).await;
    let row = assign(work, &on, Some(who), Some(1), Vec::new()).await;
    let started = start(work, who, &row).await;
    assert!(started.record.offer.is_none(), "control: {started:?}");
    (on, started)
}

fn next_id(next: &NextWork) -> &NodeId {
    match next {
        NextWork::Next(a) | NextWork::Current(a) => &a.id,
        NextWork::Waiting(rows) => panic!("waiting: {rows:?}"),
    }
}

/// Lowest rank first, and asking twice answers the same and writes nothing.
#[tokio::test]
async fn next_takes_the_lowest_rank_and_reserves_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let later = card(&work, "later").await;
    let sooner = card(&work, "sooner").await;
    assign(&work, &later, Some("b-an1"), Some(9), Vec::new()).await;
    let first = assign(&work, &sooner, Some("b-an1"), Some(1), Vec::new()).await;
    let written = work.high_water().await.expect("mark");
    for _ in 0..2 {
        let next = next_of(&work, "b-an1").await;
        assert!(
            matches!(&next, NextWork::Next(a) if a.id == first.id),
            "{next:?}"
        );
    }
    assert_eq!(work.high_water().await.expect("mark"), written, "a read");
    assert!(lines(&work, &sooner).await.is_empty());
}

/// Work someone else holds is not offered, and nothing assigned says so.
#[tokio::test]
async fn next_says_when_nothing_is_assigned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "theirs").await;
    assign(&work, &on, Some("b-an2"), Some(1), Vec::new()).await;
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if rows.is_empty()),
        "{next:?}"
    );
}

/// What it is on now comes before anything ranked lower.
#[tokio::test]
async fn next_answers_the_current_work_first() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "doing").await;
    let other = card(&work, "first").await;
    assign(&work, &other, Some("b-an1"), Some(1), Vec::new()).await;
    let doing = assign(&work, &on, Some("b-an1"), Some(5), Vec::new()).await;
    start(&work, "b-an1", &doing).await;
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Current(a) if a.id == doing.id),
        "{next:?}"
    );
}

/// Started work whose card is gone, archived or out of its column, or that
/// gained a blocker since, gives its reason and lets the next work through.
#[tokio::test]
async fn started_work_that_cannot_go_on_says_why_and_holds_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let blocker = card(&work, "blocker").await;

    let fates = ["deleted", "archived", "moved", "blocked"];
    for (i, fate) in fates.into_iter().enumerate() {
        let who = format!("b-an{}", i + 1);
        let doing = card(&work, &format!("doing-{fate}")).await;
        let row = assign(&work, &doing, Some(&who), Some(1), Vec::new()).await;
        let started = start(&work, &who, &row).await;
        match fate {
            "deleted" => {
                work.delete_card(&doing).await.expect("deleted");
            }
            "archived" => {
                work.archive_card(&doing, orch()).await.expect("archived");
            }
            "moved" => {
                work.move_card(&doing, orch(), "backlog", &columns())
                    .await
                    .expect("moved");
            }
            _ => {
                rewrite(
                    &work,
                    &started,
                    Some(&who),
                    active(),
                    vec![blocker.id.clone()],
                )
                .await
                .expect("blocked");
            }
        }
        let alone = next_of(&work, &who).await;
        let NextWork::Waiting(rows) = &alone else {
            panic!("{fate}: {alone:?}")
        };
        assert_eq!(rows.len(), 1, "{fate}: {rows:?}");
        assert_eq!(rows[0].0.id, row.id, "{fate}");
        let said = match &rows[0].1 {
            QueueWait::CardGone => "deleted",
            QueueWait::Archived => "archived",
            QueueWait::NotEligible { column } => {
                assert_eq!(column.as_deref(), Some("backlog"));
                "moved"
            }
            QueueWait::Blocked { .. } => "blocked",
            other => panic!("{fate}: {other:?}"),
        };
        assert_eq!(said, fate);

        let after = card(&work, &format!("after-{fate}")).await;
        let then = assign(&work, &after, Some(&who), Some(2), Vec::new()).await;
        let next = next_of(&work, &who).await;
        assert!(
            matches!(&next, NextWork::Next(a) if a.id == then.id),
            "{fate}: {next:?}"
        );
    }
}

/// Prose decides nothing: a typed blocker holds work back, and its finishing
/// releases it.
#[tokio::test]
async fn a_typed_blocker_holds_work_until_it_finishes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    let second = card(&work, "second").await;
    let blocker = assign(&work, &first, Some("b-an2"), Some(1), Vec::new()).await;
    let blocked = assign(
        &work,
        &second,
        Some("b-an1"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    let next = next_of(&work, "b-an1").await;
    let NextWork::Waiting(rows) = &next else {
        panic!("{next:?}")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0.id, blocked.id);
    assert!(
        matches!(&rows[0].1, QueueWait::Blocked { by, out_of_sight: 0, gone }
            if by == &vec![blocker.id.clone()] && gone.is_empty()),
        "{rows:?}"
    );
    finish(&work, "b-an2", &blocker).await;
    assert_eq!(next_id(&next_of(&work, "b-an1").await), &blocked.id);
}

/// A card blocks until it reaches a column that releases, and not before.
#[tokio::test]
async fn a_card_blocker_releases_only_in_a_declared_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let blocker = card(&work, "blocker").await;
    let held = card(&work, "held").await;
    let row = assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;

    let moved = work
        .move_card(&blocker, orch(), "running", &columns())
        .await
        .expect("moved");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(&rows[0].1, QueueWait::Blocked { by, .. } if by == &vec![blocker.id.clone()])),
        "{next:?}"
    );
    work.move_card(&moved, orch(), "done", &columns())
        .await
        .expect("moved");
    assert_eq!(next_id(&next_of(&work, "b-an1").await), &row.id);
}

/// A question blocks until it is answered.
#[tokio::test]
async fn a_question_blocker_releases_when_answered() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "asked-on").await;
    let question = work
        .ask(
            &on.id,
            NewQuestion {
                key: "which".to_owned(),
                author: orch(),
                title: "Which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("asked");
    let held = card(&work, "held").await;
    let row = assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![question.id.clone()],
    )
    .await;
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(&rows[0].1, QueueWait::Blocked { by, .. } if by == &vec![question.id.clone()])),
        "{next:?}"
    );
    work.answer(&question, orch(), "this")
        .await
        .expect("answered");
    assert_eq!(next_id(&next_of(&work, "b-an1").await), &row.id);
}

/// A deleted blocker has not finished, so the work still waits, and its reason
/// says it is gone rather than out of the reader's sight.
#[tokio::test]
async fn a_deleted_blocker_is_said_to_be_gone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let blocker = card(&work, "blocker").await;
    let held = card(&work, "held").await;
    let row = assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    work.delete_card(&blocker).await.expect("deleted");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::Blocked { by, out_of_sight: 0, gone }
                if by.is_empty() && gone == &vec![blocker.id.clone()]
        )),
        "{next:?}"
    );
    rewrite(&work, &row, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("cleared by naming it no longer");
    assert_eq!(next_id(&next_of(&work, "b-an1").await), &row.id);
}

/// An unfinished duty whose card went still holds what waits on it. Its id
/// embeds the gone card's key, so it is counted and never named. A rewrite that
/// leaves it out keeps it, or the work would run ahead of a duty still open, and
/// only finishing that duty ends the wait.
#[tokio::test]
async fn an_assignment_blocker_on_a_deleted_card_is_counted_and_kept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "first").await;
    let blocker = assign(&work, &on, Some("b-an2"), Some(1), Vec::new()).await;
    let held = card(&work, "held").await;
    let row = assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    let before = next_of(&work, "b-an1").await;
    assert!(
        matches!(&before, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::Blocked { by, out_of_sight: 0, .. } if by == &vec![blocker.id.clone()]
        )),
        "control: named while its card stands: {before:?}"
    );

    work.delete_card(&on).await.expect("deleted");
    let next = next_of(&work, "b-an1").await;
    let NextWork::Waiting(rows) = &next else {
        panic!("{next:?}")
    };
    assert!(
        matches!(&rows[0].1, QueueWait::Blocked { by, out_of_sight: 1, gone }
            if by.is_empty() && gone.is_empty()),
        "{next:?}"
    );
    assert!(
        !format!("{:?}", rows[0].1).contains("first"),
        "{:?}",
        rows[0].1
    );

    let kept = rewrite(&work, &row, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("a new rank");
    assert_eq!(kept.record.blocked_by, std::slice::from_ref(&blocker.id));
    assert!(kept.record.offer.is_none(), "still waiting: {kept:?}");
    assert!(lines(&work, &held).await.is_empty());

    rewrite(&work, &blocker, None, finished(), Vec::new())
        .await
        .expect("finished by orch");
    assert_eq!(next_id(&next_of(&work, "b-an1").await), &row.id);
    assert_eq!(lines(&work, &held).await.len(), 1, "its finish pushes");
}

/// A question out of the reader's sight is counted and never named, and a
/// rewrite by that reader keeps it; one who sees it may drop it.
#[tokio::test]
async fn a_question_out_of_sight_is_counted_and_a_rewrite_keeps_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let secret = card_in(&work, "secret-plan", "secret").await;
    let question = work
        .ask(
            &secret.id,
            NewQuestion {
                key: "secret-question".to_owned(),
                author: orch(),
                title: "Which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("asked");
    let held = card(&work, "held").await;
    let row = assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![question.id.clone()],
    )
    .await;

    let seen = next_of(&work, "b-an1").await;
    assert!(
        matches!(&seen, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::Blocked { by, out_of_sight: 0, .. } if by == &vec![question.id.clone()]
        )),
        "control: {seen:?}"
    );
    let hidden = hiding("secret");
    let next = work
        .queue_next("b-an1", hidden.rules())
        .await
        .expect("next");
    let NextWork::Waiting(rows) = &next else {
        panic!("{next:?}")
    };
    assert!(
        matches!(&rows[0].1, QueueWait::Blocked { by, out_of_sight: 1, gone }
            if by.is_empty() && gone.is_empty()),
        "{next:?}"
    );
    assert!(
        !format!("{:?}", rows[0].1).contains("secret-question"),
        "{:?}",
        rows[0].1
    );

    let kept = work
        .assignment_set(
            set_of(&held.id, Some("b-an1"), Some(2), waiting(), Vec::new()),
            Some(row.version),
            hidden.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("a new rank");
    assert_eq!(kept.record.blocked_by, std::slice::from_ref(&question.id));
    let dropped = rewrite(&work, &kept, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("by one who sees it");
    assert!(dropped.record.blocked_by.is_empty(), "{dropped:?}");
}

/// A private blocker deleted since says nothing of itself to a reader: nothing
/// left proves it may be named, so no surface prints its id.
#[tokio::test]
async fn a_private_blocker_deleted_since_is_still_never_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let secret = card_in(&work, "secret-plan", "secret").await;
    let held = card(&work, "held").await;
    assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![secret.id.clone()],
    )
    .await;
    let hidden = hiding("secret");
    work.delete_card(&secret).await.expect("deleted");
    let next = work
        .queue_next("b-an1", hidden.rules())
        .await
        .expect("next");
    let NextWork::Waiting(rows) = &next else {
        panic!("{next:?}")
    };
    let head = work.head().await.expect("head");
    assert!(
        !hylla_work::sees_blocker(&hidden.sight, &head, &secret.id).expect("reads"),
        "no surface may print its id"
    );
    assert!(
        matches!(&rows[0].1, QueueWait::Blocked { by, out_of_sight: 0, gone }
            if by.is_empty() && gone.len() == 1),
        "{next:?}"
    );
}

/// Each reason a row cannot be handed over is its own, and a finished row is
/// no reason at all.
#[tokio::test]
async fn each_wait_is_said() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "unranked").await;
    assign(&work, &on, Some("b-an1"), None, Vec::new()).await;
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(rows[0].1, QueueWait::NoRank)),
        "{next:?}"
    );
    let on = work.head().await.expect("head").node(&on.id).expect("card");
    work.archive_card(&on, orch()).await.expect("archive");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(rows[0].1, QueueWait::Archived)),
        "{next:?}"
    );

    let out = card_in(&work, "out", "backlog").await;
    assign(&work, &out, Some("b-an2"), Some(1), Vec::new()).await;
    let next = next_of(&work, "b-an2").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::NotEligible { column } if column.as_deref() == Some("backlog")
        )),
        "{next:?}"
    );

    let gone = card(&work, "gone").await;
    assign(&work, &gone, Some("b-an3"), Some(1), Vec::new()).await;
    work.delete_card(&gone).await.expect("deleted");
    let next = next_of(&work, "b-an3").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(rows[0].1, QueueWait::CardGone)),
        "{next:?}"
    );

    let mut more = quiet();
    more.queue.states.push(QueueState {
        name: "parked".to_owned(),
        means: QueueStateMeans::Waiting,
    });
    let parked = card(&work, "parked").await;
    work.assignment_set(
        set_of(
            &parked.id,
            Some("b-an4"),
            Some(1),
            "parked".to_owned(),
            Vec::new(),
        ),
        None,
        more.rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("written while declared");
    let next = next_of(&work, "b-an4").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::UndeclaredState { state } if state == "parked"
        )),
        "{next:?}"
    );

    let done_on = card(&work, "finished").await;
    let row = assign(&work, &done_on, Some("r0"), Some(1), Vec::new()).await;
    finish(&work, "r0", &row).await;
    let next = next_of(&work, "r0").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if rows.is_empty()),
        "{next:?}"
    );
}

/// A card out of the reader's sight gives no row.
#[tokio::test]
async fn a_card_the_reader_cannot_see_gives_no_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let secret = card_in(&work, "secret", "secret").await;
    assign(&work, &secret, Some("b-an1"), Some(1), Vec::new()).await;
    let next = work
        .queue_next("b-an1", hiding("secret").rules())
        .await
        .expect("next");
    assert!(
        matches!(&next, NextWork::Waiting(rows) if rows.is_empty()),
        "{next:?}"
    );
    let seen = work
        .queue_next("b-an1", given().rules())
        .await
        .expect("next");
    assert!(
        matches!(&seen, NextWork::Waiting(rows) if !rows.is_empty()),
        "control: {seen:?}"
    );
}

/// A real blocker out of sight is counted, never named.
#[tokio::test]
async fn a_blocker_out_of_sight_is_counted_and_not_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let secret = card_in(&work, "secret-plan", "secret").await;
    let held = card(&work, "held").await;
    assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![secret.id.clone()],
    )
    .await;
    let next = work
        .queue_next("b-an1", hiding("secret").rules())
        .await
        .expect("next");
    let NextWork::Waiting(rows) = &next else {
        panic!("{next:?}")
    };
    assert!(
        matches!(&rows[0].1, QueueWait::Blocked { by, out_of_sight: 1, gone }
            if by.is_empty() && gone.is_empty()),
        "{rows:?}"
    );
    assert!(
        !format!("{:?}", rows[0].1).contains("secret-plan"),
        "{:?}",
        rows[0].1
    );
}

/// A rewrite names what it sees; a blocker its writer cannot see stays, and
/// one it can see goes when no longer named.
#[tokio::test]
async fn a_rewrite_keeps_a_blocker_its_writer_cannot_see() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let secret = card_in(&work, "secret-plan", "secret").await;
    let open_one = card(&work, "open-one").await;
    let held = card(&work, "held").await;
    let row = assign(
        &work,
        &held,
        Some("b-an1"),
        Some(1),
        vec![secret.id.clone(), open_one.id.clone()],
    )
    .await;
    let written = work
        .assignment_set(
            set_of(&held.id, Some("b-an1"), Some(3), waiting(), Vec::new()),
            Some(row.version),
            hiding("secret").rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("rank changed");
    assert_eq!(written.record.blocked_by, std::slice::from_ref(&secret.id));
    assert_eq!(written.record.rank, Some(3));
    let next = work
        .queue_next("b-an1", hiding("secret").rules())
        .await
        .expect("next");
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(&rows[0].1, QueueWait::Blocked { out_of_sight: 1, .. })),
        "{next:?}"
    );
    let cleared = work
        .assignment_set(
            set_of(&held.id, Some("b-an1"), Some(3), waiting(), Vec::new()),
            Some(written.version),
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("cleared by one who sees it");
    assert!(cleared.record.blocked_by.is_empty(), "{cleared:?}");
}

/// Saying it is free hands the work over once: the offer and its one addressed
/// line land together, written as the queue, naming their cause.
#[tokio::test]
async fn available_hands_over_once_with_one_addressed_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let given_row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let offered = work
        .queue_available("b-an1", given().rules())
        .await
        .expect("available");
    let NextWork::Next(offered) = offered else {
        panic!("{offered:?}")
    };
    assert_eq!(offered.id, given_row.id);
    assert_ne!(offered.version, given_row.version);
    let offer = offered.record.offer.clone().expect("the offer");
    assert_eq!(offer.cause, QueueTrigger::Available);
    assert_eq!(offer.by, "b-an1");
    assert_eq!(offer.generation, offered.version, "the version it carried");

    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].id, offer.line);
    assert_eq!(said[0].to, ["b-an1"]);
    assert_eq!(said[0].author.as_str(), given().queue.writes_as);
    assert!(
        said[0].body.contains("hylla_board_next"),
        "{}",
        said[0].body
    );
    assert!(
        said[0].body.contains(&offered.version.to_string()),
        "the line names the generation it hands over: {}",
        said[0].body
    );

    let again = work
        .queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert!(
        matches!(&again, NextWork::Next(a) if a.version == offered.version),
        "{again:?}"
    );
    assert_eq!(lines(&work, &on).await.len(), 1, "no second line");
}

/// Every line's `caused_by` names a recorded event, and that event names what
/// happened: never the row handed over, for a cause that is not that row.
#[tokio::test]
async fn a_line_is_caused_by_a_recorded_event_naming_what_happened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    let free = card(&work, "free").await;
    assign(&work, &free, Some("b-an1"), Some(1), Vec::new()).await;
    let offered = work
        .queue_available("b-an1", given().rules())
        .await
        .expect("available");
    let said = lines(&work, &free).await;
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Available);
    assert_eq!(event.by, "b-an1");
    assert_eq!(event.source, None, "a word from the agent, on nothing");
    let NextWork::Next(offered) = offered else {
        panic!("{offered:?}")
    };
    let first_finished = finish(&work, "b-an1", &offered).await;
    assert_eq!(first_finished.id, offered.id);

    let assigned = card(&work, "assigned").await;
    let written = assign_live(&work, &assigned, "b-an2", 1).await;
    let said = lines(&work, &assigned).await;
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Assigned);
    assert_eq!(event.by, "orch");
    assert_eq!(
        event.source,
        Some(QueueEventSource {
            node: written.id.clone(),
            version: written.version,
        })
    );

    let doing = card(&work, "doing").await;
    let after = card(&work, "after").await;
    let row = assign(&work, &doing, Some("b-an3"), Some(1), Vec::new()).await;
    assign(&work, &after, Some("b-an3"), Some(2), Vec::new()).await;
    let done = finish(&work, "b-an3", &row).await;
    let said = lines(&work, &after).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Finished);
    assert_eq!(event.by, "b-an3");
    assert_eq!(
        event.source,
        Some(QueueEventSource {
            node: done.id.clone(),
            version: done.version,
        }),
        "the finished row, not the row handed over"
    );
    let offer = now(&work, &after).await.record.offer.expect("offered");
    let head = work.head().await.expect("head");
    let caused = head.edges_from(&said[0].id).expect("edges");
    assert!(
        caused
            .iter()
            .any(|e| e.kind == WorkEdgeKind::CausedBy && e.to == offer.event),
        "the offer and the line name one event: {caused:?}"
    );
}

/// A queue that does not declare an event hands nothing over on that event,
/// for each event, but still says what is next.
#[tokio::test]
async fn an_undeclared_trigger_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let without = |trigger: QueueTrigger| {
        let mut less = given();
        less.queue.triggers.retain(|t| *t != trigger);
        less
    };

    let on = card(&work, "available").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let next = work
        .queue_available("b-an1", without(QueueTrigger::Available).rules())
        .await
        .expect("available");
    assert!(
        matches!(&next, NextWork::Next(a) if a.version == row.version),
        "{next:?}"
    );
    assert!(lines(&work, &on).await.is_empty());

    let on = card(&work, "assigned").await;
    let row = work
        .assignment_set(
            set_of(&on.id, Some("b-an2"), Some(1), waiting(), Vec::new()),
            None,
            without(QueueTrigger::Assigned).rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("written");
    assert!(row.record.offer.is_none(), "{row:?}");
    assert!(lines(&work, &on).await.is_empty());

    let doing = card(&work, "doing").await;
    let after = card(&work, "after").await;
    let row = assign(&work, &doing, Some("b-an3"), Some(1), Vec::new()).await;
    assign(&work, &after, Some("b-an3"), Some(2), Vec::new()).await;
    let started = start(&work, "b-an3", &row).await;
    work.assignment_report(
        "b-an3",
        &started.id,
        started.version,
        &finished(),
        None,
        without(QueueTrigger::Finished).rules(),
        &limits(),
    )
    .await
    .expect("finished");
    assert!(lines(&work, &after).await.is_empty());

    let blocker = card(&work, "blocker").await;
    let held = card(&work, "held").await;
    let blocking = assign(&work, &blocker, Some("r0"), Some(1), Vec::new()).await;
    assign(&work, &held, Some("r1"), Some(1), vec![blocking.id.clone()]).await;
    let started = start(&work, "r0", &blocking).await;
    work.assignment_report(
        "r0",
        &started.id,
        started.version,
        &finished(),
        None,
        without(QueueTrigger::Released).rules(),
        &limits(),
    )
    .await
    .expect("finished");
    assert!(lines(&work, &held).await.is_empty());

    let on = card(&work, "moved-on").await;
    let row = assign(&work, &on, Some("r2"), Some(1), Vec::new()).await;
    let started = start(&work, "r2", &row).await;
    let control = work
        .assignment_set(
            set_of(&on.id, Some("r3"), Some(1), active(), Vec::new()),
            Some(started.version),
            without(QueueTrigger::Assigned).rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("reassigned");
    assert_eq!(control.record.assignee.as_deref(), Some("r3"));
    assert!(
        lines(&work, &on).await.is_empty(),
        "an undeclared event sends neither the stop nor the handover"
    );
}

/// Being assigned hands over what becomes next, and nothing lower-ranked while
/// better work waits. The row and its line land in one write, so a crash
/// leaves both or neither.
#[tokio::test]
async fn being_assigned_hands_over_in_the_same_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    let second = card(&work, "second").await;
    let top = assign_live(&work, &first, "b-an1", 1).await;
    let offer = top.record.offer.clone().expect("handed over by the write");
    assert_eq!(offer.cause, QueueTrigger::Assigned);
    assert_eq!(offer.generation, top.version);
    assert_eq!(top.author.as_str(), "orch", "the writer wrote this version");
    let said = lines(&work, &first).await;
    assert_eq!(said.len(), 1);
    let head = work.head().await.expect("head");
    assert_eq!(
        head.version(&top.id).expect("row").window.snapshot_start,
        head.version(&said[0].id)
            .expect("line")
            .window
            .snapshot_start,
        "one write"
    );

    let lower = assign_live(&work, &second, "b-an1", 5).await;
    assert!(lower.record.offer.is_none(), "better work is still first");
    assert!(lines(&work, &second).await.is_empty());
    assert_eq!(lines(&work, &first).await.len(), 1, "no second line");
}

/// A row with no offer, whatever left it so, is handed over by the next event
/// of each kind, through a new handle as after a restart: the correct version,
/// one line, and the event that really happened as its cause.
#[tokio::test]
async fn a_row_with_no_offer_recovers_on_the_next_event() {
    let dir = tempfile::tempdir().expect("tempdir");
    {
        let work = open(&dir).await;
        for who in ["b-an1", "b-an2", "b-an3", "b-an4"] {
            let on = card(&work, &format!("stranded-{who}")).await;
            assign(&work, &on, Some(who), Some(1), Vec::new()).await;
        }
    }
    let work = open(&dir).await;
    let stranded = |who: &str| {
        let id = work
            .id_for(WorkNodeKind::Card, &format!("stranded-{who}"))
            .expect("id");
        let head = work.head();
        async move { head.await.expect("head").node(&id).expect("card") }
    };

    let on = stranded("b-an1").await;
    let lower = card(&work, "lower").await;
    let written = assign_live(&work, &lower, "b-an1", 5).await;
    assert!(written.record.offer.is_none(), "not next: {written:?}");
    let row = now(&work, &on).await;
    let offer = row.record.offer.clone().expect("recovered");
    assert_eq!(offer.cause, QueueTrigger::Assigned);
    assert_eq!(offer.generation, row.version);
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    assert_eq!(
        event_of(&work, &said[0]).await.source.expect("source").node,
        written.id,
        "caused by the write that happened"
    );
    assert!(lines(&work, &lower).await.is_empty());

    let on = stranded("b-an2").await;
    work.queue_available("b-an2", given().rules())
        .await
        .expect("available");
    let row = now(&work, &on).await;
    assert_eq!(
        row.record.offer.expect("recovered").cause,
        QueueTrigger::Available
    );
    assert_eq!(lines(&work, &on).await.len(), 1);

    let on = stranded("b-an3").await;
    let row = now(&work, &on).await;
    let other = card(&work, "other").await;
    let top = assign(&work, &other, Some("b-an3"), Some(0), Vec::new()).await;
    finish(&work, "b-an3", &top).await;
    assert_eq!(row.id, now(&work, &on).await.id);
    let row = now(&work, &on).await;
    assert_eq!(
        row.record.offer.expect("recovered").cause,
        QueueTrigger::Finished
    );
    assert_eq!(lines(&work, &on).await.len(), 1);

    let on = stranded("b-an4").await;
    let row = now(&work, &on).await;
    let blocker = card(&work, "blocker-b4").await;
    let top = rewrite(
        &work,
        &row,
        Some("b-an4"),
        waiting(),
        vec![blocker.id.clone()],
    )
    .await
    .expect("blocked");
    assert!(top.record.offer.is_none());
    let moved = work
        .move_card(&blocker, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(pushed[0].id, row.id);
    assert_eq!(
        pushed[0].record.offer.clone().expect("recovered").cause,
        QueueTrigger::Released
    );
    assert_eq!(lines(&work, &on).await.len(), 1);
}

/// Finishing hands over the next in the same write, and the report is the
/// assignee's alone, over the version it read.
#[tokio::test]
async fn finishing_hands_over_the_next_and_only_the_assignee_may_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    let second = card(&work, "second").await;
    let row = assign(&work, &first, Some("b-an1"), Some(1), Vec::new()).await;
    let after = assign(&work, &second, Some("b-an1"), Some(2), Vec::new()).await;
    let doing = start(&work, "b-an1", &row).await;

    let someone = report(&work, "b-an2", &doing, finished(), None).await;
    assert!(
        matches!(someone, Err(WorkError::BadAssignment { .. })),
        "{someone:?}"
    );
    let stale = report(&work, "b-an1", &row, finished(), None).await;
    assert!(
        matches!(stale, Err(WorkError::AssignmentDrift { .. })),
        "{stale:?}"
    );
    assert!(
        lines(&work, &second).await.is_empty(),
        "a refusal writes nothing"
    );

    let done = report(&work, "b-an1", &doing, finished(), None)
        .await
        .expect("finished");
    let said = lines(&work, &second).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let then = now(&work, &second).await;
    assert_eq!(then.id, after.id);
    let offer = then.record.offer.expect("offered");
    assert_eq!(offer.cause, QueueTrigger::Finished);
    assert_eq!(offer.line, said[0].id);
    let head = work.head().await.expect("head");
    assert_eq!(
        head.version(&done.id).expect("row").window.snapshot_start,
        head.version(&said[0].id)
            .expect("line")
            .window
            .snapshot_start,
        "one write"
    );
}

/// A past assignee holds nothing: reassigned, their report is refused however
/// current the version it names.
#[tokio::test]
async fn a_past_assignee_cannot_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let was = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let moved = work
        .assignment_set(
            set_of(&on.id, Some("b-an2"), Some(1), waiting(), Vec::new()),
            Some(was.version),
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("reassigned");
    for version in [was.version, moved.version] {
        let refused = work
            .assignment_report(
                "b-an1",
                &was.id,
                version,
                &active(),
                None,
                given().rules(),
                &limits(),
            )
            .await;
        assert!(
            matches!(refused, Err(WorkError::BadAssignment { .. })),
            "{refused:?}"
        );
    }
}

/// A stop needs its reason and is held afterward, and hands over the next.
#[tokio::test]
async fn a_stop_says_why_and_hands_over_the_next() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let other = card(&work, "other").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let after = assign(&work, &other, Some("b-an1"), Some(2), Vec::new()).await;
    let bare = report(&work, "b-an1", &row, held(), None).await;
    assert!(
        matches!(bare, Err(WorkError::BadAssignment { .. })),
        "{bare:?}"
    );
    let stopped = report(&work, "b-an1", &row, held(), Some("waits on the disk"))
        .await
        .expect("stopped");
    assert_eq!(stopped.record.note.as_deref(), Some("waits on the disk"));
    assert_eq!(stopped.record.held_by.as_deref(), Some("b-an1"));

    let then = now(&work, &other).await;
    assert_eq!(then.id, after.id);
    assert_eq!(
        then.record.offer.expect("handed over").cause,
        QueueTrigger::Finished
    );
    assert_eq!(lines(&work, &other).await.len(), 1);
    assert!(
        lines(&work, &on).await.is_empty(),
        "the stopped row is not offered"
    );

    let last = now(&work, &other).await;
    report(&work, "b-an1", &last, held(), Some("this too"))
        .await
        .expect("stopped too");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(&rows[0].1, QueueWait::Held { .. })),
        "{next:?}"
    );
}

/// A report says what the row may truly become: nothing finishes that never
/// started or that something still blocks, nothing starts that may not be
/// handed over, and nothing comes back from finished. A refusal writes nothing.
#[tokio::test]
async fn a_report_cannot_make_a_false_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let blocker = card(&work, "blocker").await;

    let refused = |result: Result<Assignment, WorkError>, what: &str| match result {
        Err(WorkError::BadAssignment { .. }) => {}
        other => panic!("{what}: {other:?}"),
    };

    let on = card(&work, "never-started").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    refused(
        report(&work, "b-an1", &row, finished(), None).await,
        "finished, never started",
    );
    refused(
        report(&work, "b-an1", &row, waiting(), None).await,
        "back to waiting",
    );
    assert_eq!(now(&work, &on).await.version, row.version, "wrote nothing");

    let on = card(&work, "blocked").await;
    let row = assign(&work, &on, Some("b-an2"), Some(1), vec![blocker.id.clone()]).await;
    refused(
        report(&work, "b-an2", &row, active(), None).await,
        "started, blocked",
    );
    let stopped = report(&work, "b-an2", &row, held(), Some("why"))
        .await
        .expect("a stop needs nothing clear");
    refused(
        report(&work, "b-an2", &stopped, active(), None).await,
        "its own stop clears, but the blocker stands",
    );

    let on = card(&work, "gained-a-blocker").await;
    let row = assign(&work, &on, Some("b-an3"), Some(1), Vec::new()).await;
    let started = start(&work, "b-an3", &row).await;
    let gained = rewrite(
        &work,
        &started,
        Some("b-an3"),
        active(),
        vec![blocker.id.clone()],
    )
    .await
    .expect("orch adds a blocker");
    refused(
        report(&work, "b-an3", &gained, finished(), None).await,
        "finished with an open blocker",
    );

    let on = card_in(&work, "out", "backlog").await;
    let row = assign(&work, &on, Some("b-an4"), Some(1), Vec::new()).await;
    refused(
        report(&work, "b-an4", &row, active(), None).await,
        "started in a column nothing is handed out from",
    );

    let on = card(&work, "finished").await;
    let row = assign(&work, &on, Some("r0"), Some(1), Vec::new()).await;
    let done = finish(&work, "r0", &row).await;
    refused(
        report(&work, "r0", &done, active(), None).await,
        "back from finished",
    );
    refused(
        report(&work, "r0", &done, finished(), None).await,
        "finished twice",
    );

    // At the current version, so only the row's state can refuse it: this is
    // what tells a second session beside a live one that it is not the first.
    let on = card(&work, "started-twice").await;
    let row = assign(&work, &on, Some("r1"), Some(1), Vec::new()).await;
    let started = start(&work, "r1", &row).await;
    refused(
        report(&work, "r1", &started, active(), None).await,
        "started twice",
    );
    assert_eq!(
        now(&work, &on).await.version,
        started.version,
        "wrote nothing"
    );
}

/// An assignee clears its own stop; it cannot touch a hold the orchestrator
/// set, even one set over a stop of its own. Whoever writes a stop owns it, and
/// the reason given stays with the stop.
#[tokio::test]
async fn an_assignee_cannot_clear_a_hold_set_on_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    let on = card(&work, "embargoed").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let hold = rewrite(&work, &row, Some("b-an1"), held(), Vec::new())
        .await
        .expect("held by orch");
    assert_eq!(hold.record.held_by.as_deref(), Some("orch"));
    for (state, note) in [
        (active(), None),
        (finished(), None),
        (held(), Some("mine now")),
    ] {
        let refused = report(&work, "b-an1", &hold, state.clone(), note).await;
        assert!(
            matches!(refused, Err(WorkError::BadAssignment { .. })),
            "{state}: {refused:?}"
        );
    }
    assert_eq!(now(&work, &on).await.version, hold.version, "wrote nothing");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::Held { by: Some(by), .. } if by == "orch"
        )),
        "{next:?}"
    );

    let released = rewrite(&work, &hold, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("orch clears it");
    assert_eq!(released.record.held_by, None);
    start(&work, "b-an1", &released).await;

    let on = card(&work, "stopped").await;
    let row = assign(&work, &on, Some("b-an2"), Some(1), Vec::new()).await;
    let stopped = report(&work, "b-an2", &row, held(), Some("disk"))
        .await
        .expect("stopped");
    let own = card(&work, "own-stop").await;
    let own_row = assign(&work, &own, Some("b-an3"), Some(1), Vec::new()).await;
    let own_stop = report(&work, "b-an3", &own_row, held(), Some("disk"))
        .await
        .expect("stopped");
    let back = report(&work, "b-an3", &own_stop, active(), None)
        .await
        .expect("its own stop");
    assert_eq!(back.record.held_by, None, "control: its own stop clears");
    assert_eq!(back.record.note, None);

    let embargo = rewrite(&work, &stopped, Some("b-an2"), held(), Vec::new())
        .await
        .expect("orch holds it");
    assert_eq!(embargo.record.held_by.as_deref(), Some("orch"));
    assert_eq!(embargo.record.note.as_deref(), Some("disk"));
    let refused = report(&work, "b-an2", &embargo, active(), None).await;
    assert!(
        matches!(refused, Err(WorkError::BadAssignment { .. })),
        "{refused:?}"
    );
    assert_eq!(
        now(&work, &on).await.version,
        embargo.version,
        "wrote nothing"
    );
}

async fn ask_on(work: &WorkGraph, on: &WorkNode, key: &str) -> WorkNode {
    work.ask(
        &on.id,
        NewQuestion {
            key: key.to_owned(),
            author: orch(),
            title: format!("Approve {key}?"),
            body: "approve?".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        },
        &limits(),
        &[],
    )
    .await
    .expect("asked")
}

/// `hold` stands as orch wrote it, no line went with what just happened, and its
/// assignee's report is refused whatever it says.
async fn assert_orch_still_holds(
    work: &WorkGraph,
    on: &WorkNode,
    hold: &Assignment,
    lines_then: usize,
    after: &str,
) {
    assert_eq!(&now(work, on).await, hold, "{after}: the row changed");
    assert_eq!(
        lines(work, on).await.len(),
        lines_then,
        "{after}: a line went out"
    );
    for (state, note) in [
        (active(), None),
        (finished(), None),
        (held(), Some("mine now")),
    ] {
        let refused = report(work, "b-an1", hold, state.clone(), note).await;
        assert!(
            matches!(refused, Err(WorkError::BadAssignment { .. })),
            "{after}, reporting {state}: {refused:?}"
        );
    }
    let next = next_of(work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Waiting(rows) if matches!(
            &rows[0].1,
            QueueWait::Held { by: Some(by), .. } if by == "orch"
        )),
        "{after}: {next:?}"
    );
}

/// The board declares who holds and who hears an escalation, so no name is
/// compiled in: on a board declaring `lead`, lead sets and lifts a hold, `orch`
/// is any other writer, and a row with no owner escalates to lead.
#[tokio::test]
async fn the_board_declares_who_holds_and_who_hears_an_escalation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut lead = quiet();
    lead.queue.holds_by = hylla_settings::HoldsBy::one("lead");
    let write = |by: &str, on: &WorkNode, state: String| AssignmentSet {
        author: Author::new(by).expect("author"),
        ..set_of(&on.id, Some("b-an1"), Some(1), state, Vec::new())
    };

    let on = card(&work, "declared-hold").await;
    let row = work
        .assignment_set(
            write("lead", &on, waiting()),
            None,
            lead.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("first write");
    let hold = work
        .assignment_set(
            write("lead", &on, held()),
            Some(row.version),
            lead.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("lead holds it");
    assert_eq!(hold.record.held_by.as_deref(), Some("lead"));

    let refused = work
        .assignment_set(
            write("orch", &on, waiting()),
            Some(hold.version),
            lead.rules(),
            &known(),
            &limits(),
        )
        .await;
    assert!(
        matches!(
            refused,
            Err(AssignmentError::Work(WorkError::BadAssignment { .. }))
        ),
        "{refused:?}"
    );
    assert_eq!(now(&work, &on).await.version, hold.version, "wrote nothing");

    let other = card(&work, "orch-cannot-stop").await;
    let refused = work
        .assignment_set(
            write("orch", &other, held()),
            None,
            lead.rules(),
            &known(),
            &limits(),
        )
        .await;
    assert!(
        matches!(
            refused,
            Err(AssignmentError::Work(WorkError::BadAssignment { .. }))
        ),
        "{refused:?}"
    );

    let lifted = work
        .assignment_set(
            write("lead", &on, waiting()),
            Some(hold.version),
            lead.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("lead lifts it");
    assert_eq!(lifted.record.held_by, None);

    let holes = work
        .queue_holes(
            Some(lead.rules()),
            &Author::new("human").expect("developer"),
            time::OffsetDateTime::now_utc(),
            |_, _| panic!("no deleted cards"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .expect("holes");
    let unowned = holes
        .rows
        .iter()
        .find(|row| row.card_key == "orch-cannot-stop")
        .expect("the card with no assignment shows");
    assert_eq!(unowned.escalate_to, "lead", "{unowned:?}");

    // A declared alias means its session, at both places the name is read.
    let mut renamed = quiet();
    renamed.queue.holds_by = hylla_settings::HoldsBy::one("lead-before");
    renamed.names = names_of(&[("lead-before", "lead")]);
    let holes = work
        .queue_holes(
            Some(renamed.rules()),
            &Author::new("human").expect("developer"),
            time::OffsetDateTime::now_utc(),
            |_, _| panic!("no deleted cards"),
            |_, _| Ok(HoleEvidence::default()),
        )
        .await
        .expect("holes");
    let unowned = holes
        .rows
        .iter()
        .find(|row| row.card_key == "orch-cannot-stop")
        .expect("the card with no assignment shows");
    assert_eq!(unowned.escalate_to, "lead", "{unowned:?}");
    let stopped = work
        .assignment_set(
            write("lead", &other, held()),
            None,
            renamed.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("lead goes by the alias the board declares");
    assert_eq!(stopped.record.held_by.as_deref(), Some("lead"));
}

/// A write of `state` on `on`, staffed by `who`, under `by`'s name.
fn written_by(by: &str, on: &WorkNode, who: &str, state: String) -> AssignmentSet {
    AssignmentSet {
        author: Author::new(by).expect("author"),
        ..set_of(&on.id, Some(who), Some(1), state, Vec::new())
    }
}

/// `by`'s write over `hold` is refused because `holder` alone may change it, and
/// nothing landed.
async fn assert_only_holder_changes(
    work: &WorkGraph,
    on: &WorkNode,
    hold: &Assignment,
    by: &str,
    holder: &str,
    rules: QueueRules<'_>,
) {
    let assignee = hold.record.assignee.as_deref().expect("staffed");
    for state in [waiting(), active(), finished()] {
        let refused = work
            .assignment_set(
                written_by(by, on, assignee, state.clone()),
                Some(hold.version),
                rules,
                &known(),
                &limits(),
            )
            .await;
        assert!(
            matches!(
                &refused,
                Err(AssignmentError::Work(WorkError::BadAssignment { reason }))
                    if reason.contains("matches holds_by (") && reason.contains(&format!("`{holder}`"))
            ),
            "{by} writing {state}: {refused:?}"
        );
    }
    assert_eq!(now(work, on).await.version, hold.version, "{by} wrote");
}

/// A declared holder is the only authority over a hold, so changing the
/// declaration moves the authority and never frees the hold, even with no alias
/// tying the two names together. An assignee's own stop stays its own.
#[tokio::test]
async fn a_hold_stays_held_when_the_board_declares_another_holder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "redeclared-hold").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let hold = rewrite(&work, &row, Some("b-an1"), held(), Vec::new())
        .await
        .expect("held by orch");
    assert_eq!(hold.record.held_by.as_deref(), Some("orch"));

    let mut redeclared = quiet();
    redeclared.queue.holds_by = hylla_settings::HoldsBy::one("lead");
    for by in ["r1", "orch", "b-an1"] {
        assert_only_holder_changes(&work, &on, &hold, by, "lead", redeclared.rules()).await;
    }
    let reported = work
        .assignment_report(
            "b-an1",
            &hold.id,
            hold.version,
            &active(),
            None,
            redeclared.rules(),
            &limits(),
        )
        .await;
    assert!(
        matches!(reported, Err(WorkError::BadAssignment { .. })),
        "{reported:?}"
    );
    assert_eq!(now(&work, &on).await.version, hold.version, "wrote nothing");

    let lifted = work
        .assignment_set(
            written_by("lead", &on, "b-an1", waiting()),
            Some(hold.version),
            redeclared.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("the new holder lifts it");
    assert_eq!(lifted.record.held_by, None);

    let own = card(&work, "own-stop-redeclared").await;
    let own_row = assign(&work, &own, Some("b-an2"), Some(1), Vec::new()).await;
    let stopped = report(&work, "b-an2", &own_row, held(), Some("disk"))
        .await
        .expect("its own stop");
    let cleared = work
        .assignment_report(
            "b-an2",
            &stopped.id,
            stopped.version,
            &active(),
            None,
            redeclared.rules(),
            &limits(),
        )
        .await
        .expect("control: an assignee clears its own stop");
    assert_eq!(cleared.record.held_by, None);

    let other = card(&work, "own-stop-overwritten").await;
    let other_row = assign(&work, &other, Some("b-an3"), Some(1), Vec::new()).await;
    let stopped = report(&work, "b-an3", &other_row, held(), Some("disk"))
        .await
        .expect("its own stop");
    let overwritten = work
        .assignment_set(
            written_by("r1", &other, "b-an3", waiting()),
            Some(stopped.version),
            redeclared.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("control: another writer may write over an assignee's own stop");
    assert_eq!(overwritten.record.held_by, None);
}

/// A rename does not end what its holder set: the hold follows the session under
/// its new name, and another writer still cannot touch it.
#[tokio::test]
async fn a_hold_under_an_old_name_follows_its_holder_renamed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "renamed-hold").await;
    let mut before = quiet();
    before.queue.holds_by = hylla_settings::HoldsBy::one("lead-before");
    let row = work
        .assignment_set(
            written_by("lead-before", &on, "b-an1", waiting()),
            None,
            before.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("first write");
    let hold = work
        .assignment_set(
            written_by("lead-before", &on, "b-an1", held()),
            Some(row.version),
            before.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("held under the old name");
    assert_eq!(hold.record.held_by.as_deref(), Some("lead-before"));

    let mut after = quiet();
    after.queue.holds_by = hylla_settings::HoldsBy::one("lead");
    after.names = names_of(&[("lead-before", "lead")]);
    assert_only_holder_changes(&work, &on, &hold, "orch", "lead", after.rules()).await;

    let lifted = work
        .assignment_set(
            written_by("lead", &on, "b-an1", waiting()),
            Some(hold.version),
            after.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("the holder lifts it under its new name");
    assert_eq!(lifted.record.held_by, None);
}

/// The holder staffing its own duty still sets a hold, not an assignee's stop, so
/// another writer cannot write over it.
#[tokio::test]
async fn a_hold_on_the_holders_own_duty_stays_the_holders() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "holder-staffs-itself").await;
    let mut own = quiet();
    own.queue.holds_by = hylla_settings::HoldsBy::one("b-an1");
    let row = work
        .assignment_set(
            written_by("b-an1", &on, "b-an1", waiting()),
            None,
            own.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("first write");
    let hold = work
        .assignment_set(
            written_by("b-an1", &on, "b-an1", held()),
            Some(row.version),
            own.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("the holder holds it");
    assert_eq!(hold.record.held_by.as_deref(), Some("b-an1"));

    assert_only_holder_changes(&work, &on, &hold, "r1", "b-an1", own.rules()).await;

    let lifted = work
        .assignment_set(
            written_by("b-an1", &on, "b-an1", waiting()),
            Some(hold.version),
            own.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("control: the holder lifts it");
    assert_eq!(lifted.record.held_by, None);
}

/// An assignee's own stop stays its own after a rename, so the stored old name
/// and the assignee's old name are both read as the session they mean, and another
/// writer may still write over it.
#[tokio::test]
async fn an_own_stop_under_an_old_name_stays_an_own_stop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "own-stop-renamed").await;
    let row = assign(&work, &on, Some("b-an2"), Some(1), Vec::new()).await;
    let stopped = report(&work, "b-an2", &row, held(), Some("disk"))
        .await
        .expect("its own stop");
    assert_eq!(stopped.record.held_by.as_deref(), Some("b-an2"));

    let mut renamed = quiet();
    renamed.names = names_of(&[("b-an2", "b-new")]);
    let overwritten = work
        .assignment_set(
            written_by("r1", &on, "b-an2", waiting()),
            Some(stopped.version),
            renamed.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("another writer may write over an assignee's own stop");
    assert_eq!(overwritten.record.held_by, None);
    assert_eq!(overwritten.record.assignee.as_deref(), Some("b-new"));
}

/// A rename does not turn the holder's stop on its own duty into an assignee's
/// stop: the stored name means the holder now, so another writer cannot touch it.
#[tokio::test]
async fn a_hold_on_the_holders_own_duty_outlives_a_rename() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "holder-staffs-itself-renamed").await;
    let mut before = quiet();
    before.queue.holds_by = hylla_settings::HoldsBy::one("lead-before");
    let mut staffed = known();
    staffed.push("lead-before".to_owned());
    let row = work
        .assignment_set(
            written_by("lead-before", &on, "lead-before", waiting()),
            None,
            before.rules(),
            &staffed,
            &limits(),
        )
        .await
        .expect("first write");
    let hold = work
        .assignment_set(
            written_by("lead-before", &on, "lead-before", held()),
            Some(row.version),
            before.rules(),
            &staffed,
            &limits(),
        )
        .await
        .expect("held under the old name");
    assert_eq!(hold.record.held_by.as_deref(), Some("lead-before"));
    assert_eq!(hold.record.assignee.as_deref(), Some("lead-before"));

    let mut after = quiet();
    after.queue.holds_by = hylla_settings::HoldsBy::one("lead");
    after.names = names_of(&[("lead-before", "lead")]);
    assert_only_holder_changes(&work, &on, &hold, "r1", "lead", after.rules()).await;
}

/// Re-declaring what a state means can leave a stopped row naming no one. That
/// row cannot be shown to be an assignee's own stop, so only the holder changes
/// it, as a report already says. The same row under the old meaning is the control.
#[tokio::test]
async fn a_stop_naming_no_one_stays_the_holders() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "stop-naming-no-one").await;
    let declaring = |means| {
        let mut declared = quiet();
        declared.queue.states.push(QueueState {
            name: "paused".to_owned(),
            means,
        });
        declared
    };
    let before = declaring(QueueStateMeans::Waiting);
    let after = declaring(QueueStateMeans::Held);
    let row = work
        .assignment_set(
            written_by("r1", &on, "b-an1", "paused".to_owned()),
            None,
            before.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("first write");
    let paused = work
        .assignment_set(
            written_by("r2", &on, "b-an1", "paused".to_owned()),
            Some(row.version),
            before.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("control: while it means waiting, any writer writes over it");
    assert_eq!(paused.record.held_by, None);

    for by in ["r1", "b-an1"] {
        assert_only_holder_changes(&work, &on, &paused, by, "orch", after.rules()).await;
    }
    let reported = work
        .assignment_report(
            "b-an1",
            &paused.id,
            paused.version,
            &active(),
            None,
            after.rules(),
            &limits(),
        )
        .await;
    assert!(
        matches!(reported, Err(WorkError::BadAssignment { .. })),
        "{reported:?}"
    );
    assert_eq!(
        now(&work, &on).await.version,
        paused.version,
        "wrote nothing"
    );

    let lifted = work
        .assignment_set(
            written_by("orch", &on, "b-an1", waiting()),
            Some(paused.version),
            after.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("the holder lifts it");
    assert_eq!(lifted.record.held_by, None);
}

/// An approval is an orch hold, and only orch lifts it. A question blocker means
/// only "wait until answered", so neither answer lifts it, whichever way it goes.
/// Nor does a blocker's card or its own card moving, a release said again, or the
/// settling every queue write does.
#[tokio::test]
async fn an_orch_hold_outlives_every_answer_release_and_settle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "approval").await;
    let asked = card_in(&work, "asked-on", "backlog").await;
    let said_no = ask_on(&work, &asked, "no").await;
    let said_yes = ask_on(&work, &asked, "yes").await;
    let gate = card_in(&work, "gate", "backlog").await;

    // It was handed over first, so it holds an offer that nothing may renew.
    let row = assign_live(&work, &on, "b-an1", 1).await;
    assert!(row.record.offer.is_some());
    let told = lines(&work, &on).await.len();
    let hold = rewrite(
        &work,
        &row,
        Some("b-an1"),
        held(),
        vec![said_no.id.clone(), said_yes.id.clone(), gate.id.clone()],
    )
    .await
    .expect("orch holds it");
    assert_eq!(hold.record.held_by.as_deref(), Some("orch"));
    assert_eq!(
        hold.record.offer, row.record.offer,
        "settling leaves a held row's offer: the hold says nothing new to its assignee"
    );
    assert_orch_still_holds(&work, &on, &hold, told, "the hold").await;

    work.answer(&said_no, orch(), "no").await.expect("answered");
    let pushed = work
        .queue_released(&said_no.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_orch_still_holds(&work, &on, &hold, told, "an answered no").await;

    work.answer(&said_yes, orch(), "yes")
        .await
        .expect("answered");
    let pushed = work
        .queue_released(&said_yes.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_orch_still_holds(&work, &on, &hold, told, "an answered yes").await;

    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_orch_still_holds(&work, &on, &hold, told, "a blocker card released").await;

    for (node, what) in [
        (&said_no.id, "the no said again"),
        (&said_yes.id, "the yes said again"),
        (&moved.id, "the card said again"),
    ] {
        let pushed = work
            .queue_released(node, "orch", given().rules())
            .await
            .expect("released");
        assert!(pushed.is_empty(), "{what}: {pushed:?}");
        assert_orch_still_holds(&work, &on, &hold, told, what).await;
    }

    // Settling runs on every queue write, whichever row it is about.
    let free = work
        .queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert!(matches!(free, NextWork::Waiting(_)), "{free:?}");
    assert_orch_still_holds(&work, &on, &hold, told, "its assignee saying free").await;
    let other = card(&work, "other-work").await;
    let other_row = assign_live(&work, &other, "b-an2", 1).await;
    assert_orch_still_holds(&work, &on, &hold, told, "another row assigned").await;
    finish(&work, "b-an2", &other_row).await;
    assert_orch_still_holds(&work, &on, &hold, told, "another row finished").await;

    let there = work
        .move_card(&on, orch(), "running", &columns())
        .await
        .expect("moved");
    work.queue_released(&there.id, "orch", given().rules())
        .await
        .expect("released");
    assert_orch_still_holds(&work, &on, &hold, told, "its card to another column").await;
    let done = work
        .move_card(&there, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&done.id, "orch", given().rules())
        .await
        .expect("released");
    assert_orch_still_holds(&work, &on, &hold, told, "its card to a released column").await;
}

/// One card can hold one approval per act. Lifting one leaves the other as it
/// was, and the lift hands over only the work it freed.
#[tokio::test]
async fn lifting_one_hold_leaves_a_second_on_the_same_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "two-acts").await;
    let duty = |act: &str, state: String| AssignmentSet {
        duty: Some(act.to_owned()),
        ..set_of(&on.id, Some("b-an1"), Some(1), state, Vec::new())
    };
    let set = async |act: &str, state: String, base: Option<uuid::Uuid>| {
        work.assignment_set(duty(act, state), base, given().rules(), &known(), &limits())
            .await
            .expect("written")
    };
    let ship = set("ship", held(), None).await;
    let publish = set("publish", held(), None).await;
    assert_ne!(ship.id, publish.id, "two rows");
    assert_eq!(publish.record.held_by.as_deref(), Some("orch"));
    assert!(lines(&work, &on).await.is_empty(), "a hold says nothing");

    let lifted = set("ship", waiting(), Some(ship.version)).await;
    assert_eq!(lifted.record.held_by, None);

    let still = work
        .assignment(&on.id, Some("publish"))
        .await
        .expect("read")
        .expect("there");
    assert_eq!(still, publish, "the second row is exactly as it was");
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].body.contains(lifted.id.as_str()),
        "about the lifted row: {}",
        said[0].body
    );
    for (state, note) in [(active(), None), (held(), Some("mine now"))] {
        let refused = report(&work, "b-an1", &still, state.clone(), note).await;
        assert!(
            matches!(refused, Err(WorkError::BadAssignment { .. })),
            "{state}: {refused:?}"
        );
    }
    let started = start(&work, "b-an1", &lifted).await;
    assert_eq!(started.record.started_by.as_deref(), Some("b-an1"));
}

/// Work told to an agent, then held by a blocker it read and went idle on, is
/// told again by whatever frees it: the blocker's finish, the card reaching a
/// releasing column, or a rewrite that stops naming it. Once per release.
#[tokio::test]
async fn work_offered_then_blocked_is_pushed_again_when_freed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    // A card blocker reaching a releasing column.
    let on = card(&work, "by-card").await;
    let gate = card(&work, "gate").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    let blocked = rewrite(&work, &row, Some("b-an1"), waiting(), vec![gate.id.clone()])
        .await
        .expect("blocked");
    assert!(
        blocked.record.offer.is_none(),
        "the old offer is spent: {blocked:?}"
    );
    assert_eq!(lines(&work, &on).await.len(), 1, "a stop sends no line");
    assert!(matches!(
        next_of(&work, "b-an1").await,
        NextWork::Waiting(_)
    ));
    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(lines(&work, &on).await.len(), 2, "told again");
    let offer = now(&work, &on).await.record.offer.expect("offered");
    assert_eq!(offer.cause, QueueTrigger::Released);
    let again = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(lines(&work, &on).await.len(), 2, "once per release");

    // The same blocker going back and releasing again holds and frees it again.
    let back = work
        .move_card(&moved, orch(), "backlog", &columns())
        .await
        .expect("moved back");
    work.queue_released(&back.id, "orch", given().rules())
        .await
        .expect("nothing released");
    assert!(now(&work, &on).await.record.offer.is_none(), "held again");
    assert_eq!(lines(&work, &on).await.len(), 2);
    let done = work
        .move_card(&back, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&done.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(lines(&work, &on).await.len(), 3);

    // An assignment finishing, in its own write.
    let first = card(&work, "first").await;
    let duty = assign(&work, &first, Some("b-an2"), Some(1), Vec::new()).await;
    let on = card(&work, "by-duty").await;
    let row = assign_live(&work, &on, "b-an3", 1).await;
    rewrite(&work, &row, Some("b-an3"), waiting(), vec![duty.id.clone()])
        .await
        .expect("blocked");
    finish(&work, "b-an2", &duty).await;
    assert_eq!(lines(&work, &on).await.len(), 2);

    // A rewrite that stops naming it.
    let on = card(&work, "by-rewrite").await;
    let gate = card(&work, "still-open").await;
    let row = assign_live(&work, &on, "b-an4", 1).await;
    let blocked = rewrite(&work, &row, Some("b-an4"), waiting(), vec![gate.id.clone()])
        .await
        .expect("blocked");
    let clear = rewrite(&work, &blocked, Some("b-an4"), waiting(), Vec::new())
        .await
        .expect("cleared");
    assert_eq!(
        clear.record.offer.expect("offered").generation,
        clear.version
    );
    assert_eq!(lines(&work, &on).await.len(), 2);
}

/// Started work that gains a blocker is held like any other: its agent is told
/// when it is freed, saying it was started, and a second start stays refused.
#[tokio::test]
async fn started_work_blocked_then_freed_says_go_on_and_runs_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "doing").await;
    let gate = card(&work, "gate").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    let started = start(&work, "b-an1", &row).await;
    let blocked = rewrite(
        &work,
        &started,
        Some("b-an1"),
        active(),
        vec![gate.id.clone()],
    )
    .await
    .expect("blocked");
    assert!(blocked.record.offer.is_none(), "{blocked:?}");
    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 3, "the first, the stop, the way back: {said:?}");
    assert_eq!(stop_lines(&work).await.len(), 1);
    assert!(
        said.iter().any(|l| l.body.contains("already started")),
        "{said:?}"
    );
    let then = now(&work, &on).await;
    assert!(matches!(next_of(&work, "b-an1").await, NextWork::Current(a) if a.id == then.id));
    let twice = report(&work, "b-an1", &then, active(), None).await;
    assert!(
        matches!(twice, Err(WorkError::BadAssignment { .. })),
        "{twice:?}"
    );
    report(&work, "b-an1", &then, finished(), None)
        .await
        .expect("it goes on and finishes");
}

/// Work whose own card reaches a column work is handed out from is pushed: on a
/// first write there, and again after the card left that column and came back.
#[tokio::test]
async fn work_on_a_card_reaching_an_eligible_column_is_pushed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let eligible = given().queue.eligible_columns[0].clone();
    let on = card_in(&work, "parked", "backlog").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    assert!(row.record.offer.is_none(), "{row:?}");
    let moved = work
        .move_card(&on, orch(), &eligible, &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Released);
    assert_eq!(event.source.expect("source").node, moved.id);

    let out = work
        .move_card(&moved, orch(), "backlog", &columns())
        .await
        .expect("moved out");
    let spent = work
        .queue_released(&out.id, "orch", given().rules())
        .await
        .expect("nothing freed");
    assert!(spent.is_empty(), "{spent:?}");
    assert!(now(&work, &on).await.record.offer.is_none(), "stopped");
    let back = work
        .move_card(&out, orch(), &eligible, &columns())
        .await
        .expect("moved back");
    work.queue_released(&back.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(lines(&work, &on).await.len(), 2, "told again");
}

/// An agent told of A, with B next, its own card `a` and `b` in an eligible column.
async fn an_agent_told_of_a_with_b_next(work: &WorkGraph) -> (WorkNode, WorkNode, Assignment) {
    let a = card(work, "a").await;
    let b = card(work, "b").await;
    assign_live(work, &a, "b-an1", 1).await;
    let later = assign_live(work, &b, "b-an1", 2).await;
    assert!(later.record.offer.is_none(), "control: {later:?}");
    assert_eq!(lines(work, &a).await.len(), 1, "control: told of a");
    (a, b, later)
}

/// A card leaving the columns work is handed out from frees its agent for its next
/// row: nothing else would tell it. One line, about that row, and a release said
/// again sends no second one.
#[tokio::test]
async fn a_card_leaving_eligibility_hands_its_agent_the_next_row_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (a, b, later) = an_agent_told_of_a_with_b_next(&work).await;

    let moved = work
        .move_card(&a, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(pushed[0].id, later.id);
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Released);
    assert_eq!(event.source.expect("source").node, moved.id);
    assert_eq!(
        lines(&work, &a).await.len(),
        1,
        "no line about the moved card"
    );
    assert_eq!(now(&work, &a).await.record.offer, None, "settled");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Next(row) if row.id == later.id),
        "{next:?}"
    );

    let again = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(lines(&work, &b).await.len(), 1, "no second line");
    assert_eq!(lines(&work, &a).await.len(), 1);
}

/// Started work whose card leaves stops holding its agent too. The one who started
/// it is told to stop, since nothing else would reach a session running it, and has
/// no started row to be told of again.
#[tokio::test]
async fn a_started_cards_leaving_hands_its_agent_the_next_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (a, b, later) = an_agent_told_of_a_with_b_next(&work).await;
    start(&work, "b-an1", &now(&work, &a).await).await;

    let moved = work
        .move_card(&a, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(pushed[0].id, later.id);
    assert_eq!(lines(&work, &b).await.len(), 1);
    assert_eq!(lines(&work, &a).await.len(), 2, "its line and the stop");
    assert_eq!(stop_lines(&work).await.len(), 1);
    let settled = now(&work, &a).await;
    assert_eq!(settled.record.started_by, None, "{settled:?}");
    assert_eq!(settled.record.offer, None, "{settled:?}");
}

/// A queue not declaring the event sends nothing, and the stop still spends what
/// it stopped, whatever the queue declares.
#[tokio::test]
async fn a_card_leaving_sends_nothing_when_released_is_undeclared() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (a, b, _) = an_agent_told_of_a_with_b_next(&work).await;
    let mut less = given();
    less.queue.triggers.retain(|t| *t != QueueTrigger::Released);

    let moved = work
        .move_card(&a, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", less.rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert!(lines(&work, &b).await.is_empty());
    assert_eq!(lines(&work, &a).await.len(), 1);
    assert_eq!(now(&work, &a).await.record.offer, None, "spent");
}

/// What holds the next row still holds it: a card leaving frees its agent, never
/// its other work. Neither a stop nor an open blocker sends a line.
#[tokio::test]
async fn a_card_leaving_leaves_the_next_rows_hold_and_blocker_standing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (a, b, later) = an_agent_told_of_a_with_b_next(&work).await;
    let hold = rewrite(&work, &later, Some("b-an1"), held(), Vec::new())
        .await
        .expect("orch holds it");
    assert_eq!(hold.record.held_by.as_deref(), Some("orch"));

    let moved = work
        .move_card(&a, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert!(lines(&work, &b).await.is_empty());
    assert_eq!(lines(&work, &a).await.len(), 1);
    assert_eq!(now(&work, &b).await.version, hold.version, "still held");
    assert!(
        matches!(next_of(&work, "b-an1").await, NextWork::Waiting(_)),
        "nothing to go on with"
    );

    let first = card(&work, "first").await;
    let second = card(&work, "second").await;
    let gate = card_in(&work, "gate", "backlog").await;
    assign_live(&work, &first, "b-an2", 1).await;
    assign(
        &work,
        &second,
        Some("b-an2"),
        Some(2),
        vec![gate.id.clone()],
    )
    .await;
    let moved = work
        .move_card(&first, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert!(lines(&work, &second).await.is_empty(), "still blocked");
}

/// An agent told of `lesser`, then of `better`, both on cards in an eligible column.
async fn an_agent_told_of_lesser_then_better(work: &WorkGraph) -> (WorkNode, WorkNode) {
    let lesser = card(work, "lesser").await;
    let better = card(work, "better").await;
    assign_live(work, &lesser, "b-an1", 5).await;
    let top = assign_live(work, &better, "b-an1", 1).await;
    assert!(top.record.offer.is_some(), "control: {top:?}");
    assert_eq!(lines(work, &lesser).await.len(), 1, "control: told first");
    (lesser, better)
}

/// Whichever write first sees that work stopped spends its offer, so that write must
/// hand its agent the next row, for every kind of write: nothing later can tell the
/// agent was passed over. The one said free still gets its own row back.
#[tokio::test]
async fn any_write_that_stops_work_tells_its_agent_of_what_it_passed_over() {
    for writer in ["available", "report", "assign", "release"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let (lesser, better) = an_agent_told_of_lesser_then_better(&work).await;
        let own = card(&work, "own").await;
        let own_row = assign_live(&work, &own, "b-an2", 1).await;
        let gate = card(&work, "gate").await;
        let waits_on = card(&work, "waits-on").await;
        assign(
            &work,
            &waits_on,
            Some("b-an3"),
            Some(1),
            vec![gate.id.clone()],
        )
        .await;
        let moved = work
            .move_card(&better, orch(), "backlog", &columns())
            .await
            .expect("moved with nothing told");
        assert_eq!(lines(&work, &lesser).await.len(), 1, "{writer}: control");

        match writer {
            "available" => {
                let free = work
                    .queue_available("b-an2", given().rules())
                    .await
                    .expect("available");
                assert_eq!(next_id(&free), &own_row.id, "its own row, no one else's");
            }
            "report" => {
                start(&work, "b-an2", &own_row).await;
            }
            "assign" => {
                let other = card(&work, "other").await;
                assign_live(&work, &other, "b-an4", 1).await;
            }
            _ => {
                let done = work
                    .move_card(&gate, orch(), "done", &columns())
                    .await
                    .expect("moved");
                work.queue_released(&done.id, "orch", given().rules())
                    .await
                    .expect("released");
            }
        }

        let said = lines(&work, &lesser).await;
        assert_eq!(said.len(), 2, "{writer}: told again: {said:?}");
        let offer = now(&work, &lesser).await.record.offer.expect("offered");
        assert_eq!(offer.cause, QueueTrigger::Released, "{writer}");
        let line = said
            .iter()
            .find(|line| line.id == offer.line)
            .expect("the offer's line");
        assert_eq!(line.to, ["b-an1"], "{writer}");
        assert!(line.body.contains("tells orch"), "{writer}: {}", line.body);
        assert_eq!(
            now(&work, &better).await.record.offer,
            None,
            "{writer}: spent"
        );
        assert_eq!(lines(&work, &better).await.len(), 1, "{writer}");
        assert_eq!(lines(&work, &own).await.len(), 1, "{writer}");

        let again = work
            .queue_released(&moved.id, "orch", given().rules())
            .await
            .expect("released");
        assert!(again.is_empty(), "{writer}: {again:?}");
        assert_eq!(lines(&work, &lesser).await.len(), 2, "{writer}: once");
    }
}

/// A blocker going back stops the work it held, so that work's agent goes on to its
/// next row, once. The blocker finishing again tells of the better work.
#[tokio::test]
async fn a_blocker_reopened_hands_its_agent_the_next_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gate = card_in(&work, "gate", "done").await;
    let lesser = card(&work, "lesser").await;
    let better = card(&work, "better").await;
    let next = assign_live(&work, &lesser, "b-an1", 5).await;
    let top = work
        .assignment_set(
            set_of(
                &better.id,
                Some("b-an1"),
                Some(1),
                waiting(),
                vec![gate.id.clone()],
            ),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    assert!(top.record.offer.is_some(), "control: it has finished");
    assert_eq!(lines(&work, &lesser).await.len(), 1, "control");

    let back = work
        .move_card(&gate, orch(), "backlog", &columns())
        .await
        .expect("moved back");
    let pushed = work
        .queue_released(&back.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(pushed[0].id, next.id);
    assert_eq!(lines(&work, &lesser).await.len(), 2, "told again");
    assert_eq!(lines(&work, &better).await.len(), 1, "no line about it");
    assert_eq!(now(&work, &better).await.record.offer, None, "spent");

    let again = work
        .queue_released(&back.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 2, "once");

    let done = work
        .move_card(&back, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&done.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(lines(&work, &better).await.len(), 2, "told again of it");
    assert_eq!(lines(&work, &lesser).await.len(), 2);
}

/// A delete stops work like a move does, by the work's own card, a card blocker or
/// a question that went with its card. Its agent goes on to its next row, once, and
/// the line names who hears the agent, since no one wrote the event but the queue.
#[tokio::test]
async fn a_delete_hands_the_agent_of_what_it_stopped_the_next_row() {
    for deleted_is in ["its own card", "a card blocker", "a question blocker"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let settings = seeded_settings(&dir).await;
        let board = Board::new(&work, &settings);
        let gate = card_in(&work, "gate", "done").await;
        let asked_on = card(&work, "asked-on").await;
        let question = ask_on(&work, &asked_on, "gate-question").await;
        work.answer(&question, orch(), "this")
            .await
            .expect("answered");
        let lesser = card(&work, "lesser").await;
        let better = card(&work, "better").await;
        let next = assign_live(&work, &lesser, "b-an1", 5).await;
        let (blocked_by, doomed) = match deleted_is {
            "its own card" => (Vec::new(), better.id.clone()),
            "a card blocker" => (vec![gate.id.clone()], gate.id.clone()),
            _ => (vec![question.id.clone()], asked_on.id.clone()),
        };
        let top = work
            .assignment_set(
                set_of(&better.id, Some("b-an1"), Some(1), waiting(), blocked_by),
                None,
                given().rules(),
                &known(),
                &limits(),
            )
            .await
            .expect("assigned");
        assert!(top.record.offer.is_some(), "{deleted_is}: control");
        assert_eq!(
            lines(&work, &lesser).await.len(),
            1,
            "{deleted_is}: control"
        );

        let doomed = work.node(&doomed).await.expect("the card");
        let done = board.delete_card(&doomed).await.expect("deleted");
        assert_eq!(done.queue_push_failed, None, "{deleted_is}");
        let ended: &[NodeId] = if deleted_is == "its own card" {
            std::slice::from_ref(&top.id)
        } else {
            &[]
        };
        assert_eq!(done.deleted.duties_ended, ended, "{deleted_is}");
        let said = lines(&work, &lesser).await;
        assert_eq!(said.len(), 2, "{deleted_is}: told again: {said:?}");
        let offer = now(&work, &lesser).await.record.offer.expect("offered");
        let line = said
            .iter()
            .find(|line| line.id == offer.line)
            .expect("the offer's line");
        assert_eq!(line.to, ["b-an1"], "{deleted_is}");
        assert!(
            line.body.contains("tells orch"),
            "{deleted_is}: {}",
            line.body
        );
        assert_eq!(event_of(&work, line).await.source, None, "{deleted_is}");
        let read = next_of(&work, "b-an1").await;
        assert!(
            matches!(&read, NextWork::Next(row) if row.id == next.id),
            "{deleted_is}: {read:?}"
        );
    }
}

/// A next row no line ever told of goes to its agent when a delete stops its better
/// work, the same as when a move does.
#[tokio::test]
async fn a_delete_of_a_told_card_tells_of_a_next_row_never_told() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let (a, b, later) = an_agent_told_of_a_with_b_next(&work).await;

    let doomed = work.node(&a.id).await.expect("the card");
    let done = Board::new(&work, &settings)
        .delete_card(&doomed)
        .await
        .expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(now(&work, &b).await.id, later.id);
}

/// Two stopped rows on one card, told before and after the next row: the newest line
/// is what the agent last heard, whichever row the write reads first. Each order is
/// run, so neither the first row read nor the last can stand in for the newest.
#[tokio::test]
async fn two_duties_stopped_together_go_by_the_newest_line() {
    for (older, newer) in [("a-duty", "z-duty"), ("z-duty", "a-duty")] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let both = card(&work, "both").await;
        let middle = card(&work, "middle").await;
        let duty = |act: &str, rank: u32| AssignmentSet {
            duty: Some(act.to_owned()),
            ..set_of(&both.id, Some("b-an1"), Some(rank), waiting(), Vec::new())
        };
        work.assignment_set(duty(older, 3), None, given().rules(), &known(), &limits())
            .await
            .expect("told first");
        assign_live(&work, &middle, "b-an1", 2).await;
        work.assignment_set(duty(newer, 1), None, given().rules(), &known(), &limits())
            .await
            .expect("told last");
        assert_eq!(lines(&work, &both).await.len(), 2, "{older}: control");
        assert_eq!(lines(&work, &middle).await.len(), 1, "{older}: control");

        let moved = work
            .move_card(&both, orch(), "backlog", &columns())
            .await
            .expect("moved");
        work.queue_released(&moved.id, "orch", given().rules())
            .await
            .expect("released");
        assert_eq!(lines(&work, &middle).await.len(), 2, "{older}: told again");
        assert_eq!(lines(&work, &both).await.len(), 2, "{older}");
    }
}

/// Work stopped that its agent heard of before its next row changes nothing that
/// agent knows: the next row is the last it heard, so it gets no second line.
#[tokio::test]
async fn stopping_older_work_sends_no_line_about_the_next_row_told_since() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (lesser, better) = an_agent_told_of_lesser_then_better(&work).await;
    assert_eq!(lines(&work, &better).await.len(), 1, "control");

    let moved = work
        .move_card(&lesser, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_eq!(now(&work, &lesser).await.record.offer, None, "spent");
    assert_eq!(lines(&work, &better).await.len(), 1, "no second line");
    assert_eq!(lines(&work, &lesser).await.len(), 1);
}

/// Work an agent began with no line about it stops it all the same, and it is told
/// so. A row told of before it began is what it goes on to, though no line came since.
#[tokio::test]
async fn stopping_work_begun_unoffered_tells_of_the_row_told_before_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let lesser = card(&work, "lesser").await;
    let better = card(&work, "better").await;
    assign_live(&work, &lesser, "b-an1", 5).await;
    let row = assign(&work, &better, Some("b-an1"), Some(1), Vec::new()).await;
    let started = start(&work, "b-an1", &row).await;
    assert!(started.record.offer.is_none(), "control: {started:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 1, "control");

    let moved = work
        .move_card(&better, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 2, "told again");
    let said = lines(&work, &better).await;
    assert_eq!(said.len(), 1, "the stop alone: {said:?}");
    assert!(said[0].body.starts_with("Stop work on"), "{}", said[0].body);
    assert_eq!(now(&work, &better).await.record.started_by, None);
}

/// A queue not declaring the event sends nothing on another's write either, and the
/// row with no offer is handed over by its agent's next event.
#[tokio::test]
async fn another_writes_stop_sends_nothing_when_released_is_undeclared() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (a, b, later) = an_agent_told_of_a_with_b_next(&work).await;
    let mut less = given();
    less.queue.triggers.retain(|t| *t != QueueTrigger::Released);
    work.move_card(&a, orch(), "backlog", &columns())
        .await
        .expect("moved");

    work.queue_available("b-an2", less.rules())
        .await
        .expect("available");
    assert_eq!(now(&work, &a).await.record.offer, None, "spent");
    assert!(lines(&work, &b).await.is_empty());

    let free = work
        .queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert_eq!(next_id(&free), &later.id);
    assert_eq!(lines(&work, &b).await.len(), 1, "its next event");
}

/// A card leaving hands over only to who it stopped or held. Another agent's next row,
/// never told, stays silent, though it is owed a line by its own next event.
#[tokio::test]
async fn a_strangers_card_leaving_tells_another_agent_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let theirs = card(&work, "theirs").await;
    let mine = card(&work, "mine").await;
    assign_live(&work, &theirs, "b-an1", 1).await;
    let row = assign(&work, &mine, Some("b-an2"), Some(1), Vec::new()).await;
    assert!(row.record.offer.is_none(), "control: {row:?}");

    let moved = work
        .move_card(&theirs, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert!(lines(&work, &mine).await.is_empty(), "silent");
    assert_eq!(now(&work, &mine).await.version, row.version);

    work.queue_available("b-an2", given().rules())
        .await
        .expect("available");
    assert_eq!(lines(&work, &mine).await.len(), 1, "control: it was owed");
}

/// A card moving among the columns work is handed out from stops nothing: its offer
/// stands and no one is told anything.
#[tokio::test]
async fn an_offered_row_moving_between_eligible_columns_sends_no_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (a, b, _) = an_agent_told_of_a_with_b_next(&work).await;
    let told = now(&work, &a).await;
    assert_eq!(a.column.as_deref(), Some("ready"), "control");

    let moved = work
        .move_card(&a, orch(), "running", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_eq!(lines(&work, &a).await.len(), 1, "no second line");
    assert!(lines(&work, &b).await.is_empty());
    assert_eq!(now(&work, &a).await.version, told.version, "row untouched");
}

/// Told of B, then of better A, an agent whose A leaves is told of B again: the
/// last it heard was A, and the write that stops A is the last to know that.
#[tokio::test]
async fn a_card_leaving_tells_again_of_the_work_it_passed_over() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let lesser = card(&work, "lesser").await;
    let better = card(&work, "better").await;
    assign_live(&work, &lesser, "b-an1", 5).await;
    let top = assign_live(&work, &better, "b-an1", 1).await;
    assert!(top.record.offer.is_some(), "{top:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 1, "control");

    let moved = work
        .move_card(&better, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 2, "told again");
    assert_eq!(lines(&work, &better).await.len(), 1);

    let again = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 2, "told once for that");
}

/// An archive and a restore are the same path as a move: an archive hands over the
/// next row once, and a restore tells of the better work it brought back.
#[tokio::test]
async fn an_archive_hands_over_the_next_row_and_a_restore_tells_of_its_own() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let (a, b, later) = an_agent_told_of_a_with_b_next(&work).await;
    let board = Board::new(&work, &settings);

    let archived = board
        .archive_outcome(&a, &orch(), true)
        .await
        .expect("archived");
    assert!(archived.changed);
    assert_eq!(archived.queue_push_failed, None);
    assert_eq!(lines(&work, &b).await.len(), 1, "the next row");
    assert_eq!(lines(&work, &a).await.len(), 1, "no line about the archive");
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Next(row) if row.id == later.id),
        "{next:?}"
    );
    let again = board
        .release(&archived.card.id, &orch())
        .await
        .expect("released");
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(lines(&work, &b).await.len(), 1, "no second line");

    let restored = board
        .archive_outcome(&archived.card, &orch(), false)
        .await
        .expect("restored");
    assert!(restored.changed);
    assert_eq!(restored.queue_push_failed, None);
    assert_eq!(lines(&work, &a).await.len(), 2, "told again");
    assert_eq!(lines(&work, &b).await.len(), 1);
    let row = now(&work, &a).await;
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Next(top) if top.id == row.id),
        "{next:?}"
    );
}

/// A session that started work no one told it of gets no line for it, whatever
/// is edited since; one put on running work by someone else does.
#[tokio::test]
async fn no_line_tells_an_agent_of_work_it_began_itself() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "doing").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let started = start(&work, "b-an1", &row).await;
    work.queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert!(lines(&work, &on).await.is_empty(), "it began it");

    let edited = rewrite(&work, &started, Some("b-an1"), active(), Vec::new())
        .await
        .expect("orch edits it");
    assert_eq!(edited.author.as_str(), "orch");
    work.queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert!(
        lines(&work, &on).await.is_empty(),
        "an edit changes nothing"
    );

    let by_orch = card(&work, "set-running").await;
    let quiet_row = assign(&work, &by_orch, Some("b-an2"), Some(1), Vec::new()).await;
    work.assignment_set(
        set_of(&by_orch.id, Some("b-an2"), Some(1), active(), Vec::new()),
        Some(quiet_row.version),
        quiet().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("set running by orch");
    work.queue_available("b-an2", given().rules())
        .await
        .expect("available");
    assert_eq!(lines(&work, &by_orch).await.len(), 1, "it did not begin it");
}

/// Reassigning tells old hands by what they may be running, not by whether a
/// line reached them: started work always tells them, even when no line ever
/// did; finished work never does; and work going to no one says so.
#[tokio::test]
async fn who_hears_that_work_left_their_hands() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    let on = card(&work, "started-unoffered").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let started = start(&work, "b-an1", &row).await;
    assert!(started.record.offer.is_none());
    rewrite(&work, &started, Some("b-an2"), active(), Vec::new())
        .await
        .expect("reassigned");
    let said = lines(&work, &on).await;
    let to_old: Vec<&WorkNode> = said.iter().filter(|l| l.to == ["b-an1"]).collect();
    assert_eq!(to_old.len(), 1, "{said:?}");
    assert!(to_old[0].body.contains("b-an2"), "{}", to_old[0].body);

    let on = card(&work, "finished-offered").await;
    let row = assign_live(&work, &on, "b-an3", 1).await;
    let done = finish(&work, "b-an3", &row).await;
    assert!(done.record.offer.is_some(), "{done:?}");
    rewrite(&work, &done, Some("b-an4"), waiting(), Vec::new())
        .await
        .expect("reopened to new hands");
    let said = lines(&work, &on).await;
    assert_eq!(
        said.iter().filter(|l| l.to == ["b-an3"]).count(),
        1,
        "only its first offer: {said:?}"
    );
    assert_eq!(
        said.iter().filter(|l| l.to == ["b-an4"]).count(),
        1,
        "{said:?}"
    );

    let on = card(&work, "to-no-one").await;
    let row = assign_live(&work, &on, "r0", 1).await;
    let started = start(&work, "r0", &row).await;
    rewrite(&work, &started, None, active(), Vec::new())
        .await
        .expect("unstaffed");
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 2, "its offer, then the stop: {said:?}");
    let stop = said
        .iter()
        .find(|l| l.body.contains("Stop work"))
        .expect("told to stop");
    assert!(stop.body.contains("no one"), "{}", stop.body);
    assert_eq!(stop.to, ["r0"]);
}

/// A stored name that later became an alias is still the same hands: an edit
/// under the new name keeps its offer and sends no line.
#[tokio::test]
async fn an_edit_under_a_later_alias_is_the_same_hands() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign_live(&work, &on, "b-an2", 1).await;
    let offer = row.record.offer.clone().expect("offered");
    let after = Given {
        names: names_of(&[("b-an2", "b-new")]),
        ..given()
    };
    let edited = work
        .assignment_set(
            set_of(&on.id, Some("b-new"), Some(3), waiting(), Vec::new()),
            Some(row.version),
            after.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("a new rank");
    assert_eq!(edited.record.assignee.as_deref(), Some("b-new"));
    assert_eq!(edited.record.offer, Some(offer), "not a new handover");
    assert_eq!(
        lines(&work, &on).await.len(),
        1,
        "no stop and no second line"
    );
}

/// Work put back in the queue under the same hands is pushed again and forgets
/// the stop; an edit that does not put it back keeps its offer and sends no line.
#[tokio::test]
async fn a_requeue_pushes_again_and_forgets_the_stop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    let spent = row.record.offer.clone().expect("offered");

    let edited = work
        .assignment_set(
            set_of(&on.id, Some("b-an1"), Some(7), waiting(), Vec::new()),
            Some(row.version),
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("a new rank");
    assert_eq!(
        edited.record.offer,
        Some(spent.clone()),
        "not a new handover"
    );
    assert_eq!(lines(&work, &on).await.len(), 1);

    let stopped = report(&work, "b-an1", &edited, held(), Some("waits on the disk"))
        .await
        .expect("stopped");
    let back = rewrite(&work, &stopped, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("requeued");
    assert_eq!(
        back.record.note, None,
        "the stop's reason goes with the stop"
    );
    let offer = back.record.offer.clone().expect("offered again");
    assert_ne!(offer.line, spent.line);
    assert_eq!(offer.generation, back.version);
    assert_eq!(lines(&work, &on).await.len(), 2);

    let started = start(&work, "b-an1", &back).await;
    let done = report(&work, "b-an1", &started, finished(), None)
        .await
        .expect("finished");
    let reopened = rewrite(&work, &done, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("reopened");
    assert_ne!(reopened.record.offer.expect("offered").line, offer.line);
    assert_eq!(lines(&work, &on).await.len(), 3);
}

/// Told of B, then of better A, an agent finishing A is told of B again: the
/// last it heard was A, and it has no other way to learn it.
#[tokio::test]
async fn work_passed_over_by_better_work_is_told_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let lesser = card(&work, "lesser").await;
    let better = card(&work, "better").await;
    assign_live(&work, &lesser, "b-an1", 5).await;
    let top = assign_live(&work, &better, "b-an1", 1).await;
    assert!(top.record.offer.is_some(), "{top:?}");
    assert_eq!(lines(&work, &lesser).await.len(), 1);
    finish(&work, "b-an1", &top).await;
    assert_eq!(lines(&work, &lesser).await.len(), 2);
    assert_eq!(
        now(&work, &lesser)
            .await
            .record
            .offer
            .expect("offered")
            .cause,
        QueueTrigger::Finished
    );
    work.queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert_eq!(lines(&work, &lesser).await.len(), 2, "told once for that");
}

/// Reassigning started work tells the one who held it and the one who now
/// holds it, in one write. One never told of it is not told it moved.
#[tokio::test]
async fn reassigning_tells_the_old_hands_and_the_new() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    let started = start(&work, "b-an1", &row).await;
    let moved = rewrite(&work, &started, Some("b-an2"), active(), Vec::new())
        .await
        .expect("reassigned");
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 3, "{said:?}");
    let to_old = said
        .iter()
        .filter(|l| l.to == ["b-an1"])
        .collect::<Vec<_>>();
    assert_eq!(to_old.len(), 2, "its offer, then that it moved: {said:?}");
    assert!(
        to_old.iter().any(|l| l.body.contains("b-an2")),
        "says who holds it now: {said:?}"
    );
    let to_new: Vec<&WorkNode> = said.iter().filter(|l| l.to == ["b-an2"]).collect();
    assert_eq!(to_new.len(), 1, "{said:?}");
    assert_eq!(
        moved.record.offer.clone().expect("offered").line,
        to_new[0].id
    );
    assert!(matches!(next_of(&work, "b-an2").await, NextWork::Current(a) if a.id == row.id));
    assert!(matches!(next_of(&work, "b-an1").await, NextWork::Waiting(rows) if rows.is_empty()));
    let head = work.head().await.expect("head");
    assert_eq!(
        head.version(&to_new[0].id)
            .expect("line")
            .window
            .snapshot_start,
        head.version(&moved.id).expect("row").window.snapshot_start,
        "one write"
    );

    report(&work, "b-an2", &moved, finished(), None)
        .await
        .expect("finished");
    assert_eq!(
        lines(&work, &on).await.len(),
        3,
        "no line for one's own word"
    );

    let quiet_on = card(&work, "never-told").await;
    let quiet_row = assign(&work, &quiet_on, Some("b-an3"), Some(1), Vec::new()).await;
    rewrite(&work, &quiet_row, Some("b-an4"), waiting(), Vec::new())
        .await
        .expect("reassigned");
    let said = lines(&work, &quiet_on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an4"]);
}

/// A name is the one current name it means, wherever it is compared: written
/// under an alias, or stored before the alias existed.
#[tokio::test]
async fn an_alias_reaches_the_same_work_as_its_current_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "under-an-alias").await;
    let row = assign_live(&work, &on, "old-name", 1).await;
    assert_eq!(row.record.assignee.as_deref(), Some("b-an1"));
    assert_eq!(lines(&work, &on).await[0].to, ["b-an1"]);
    for who in ["b-an1", "old-name"] {
        assert_eq!(next_id(&next_of(&work, who).await), &row.id, "{who}");
    }

    let renamed = card(&work, "before-a-rename").await;
    let stored = work
        .assignment_set(
            set_of(&renamed.id, Some("b-an2"), Some(1), waiting(), Vec::new()),
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("written");
    let after = Given {
        names: names_of(&[("b-an2", "b-new")]),
        ..given()
    };
    let next = work.queue_next("b-new", after.rules()).await.expect("next");
    assert_eq!(next_id(&next), &stored.id);
    let reported = work
        .assignment_report(
            "b-new",
            &stored.id,
            stored.version,
            &active(),
            None,
            after.rules(),
            &limits(),
        )
        .await
        .expect("the same session reports");
    assert_eq!(reported.author.as_str(), "b-new");

    let unknown = work
        .assignment_set(
            set_of(&renamed.id, Some("b-an11"), Some(1), waiting(), Vec::new()),
            Some(reported.version),
            given().rules(),
            &known(),
            &limits(),
        )
        .await;
    assert!(
        matches!(&unknown, Err(AssignmentError::Work(WorkError::BadAssignment { reason })) if reason.contains("b-an11")),
        "{unknown:?}"
    );
}

/// The queue writes its lines under one name, and a channel hands no session
/// what it wrote: that name, or an alias of it, is refused as an assignee. A row
/// that came to mean it later gets no offer no line could reach: that name asking
/// for the work fails loud, and it reads as ever.
#[tokio::test]
async fn the_queues_own_name_cannot_be_handed_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let mut named = known();
    named.push(given().queue.writes_as);
    named.push("queue-alias".to_owned());
    let aliased = Given {
        names: names_of(&[("queue-alias", given().queue.writes_as.as_str())]),
        ..given()
    };
    for name in [given().queue.writes_as, "queue-alias".to_owned()] {
        let refused = work
            .assignment_set(
                set_of(&on.id, Some(&name), Some(1), waiting(), Vec::new()),
                None,
                aliased.rules(),
                &named,
                &limits(),
            )
            .await;
        assert!(
            matches!(
                &refused,
                Err(AssignmentError::Work(WorkError::BadAssignment { .. }))
            ),
            "{name}: {refused:?}"
        );
    }
    assert_eq!(work.assignments().await.expect("all"), Vec::new());

    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let mut renamed = given();
    renamed.queue.writes_as = "b-an1".to_owned();
    let refused = work.queue_available("b-an1", renamed.rules()).await;
    assert!(
        matches!(refused, Err(WorkError::BadAssignment { .. })),
        "{refused:?}"
    );
    assert_eq!(now(&work, &on).await.version, row.version);
    assert!(work.queue_next("b-an1", renamed.rules()).await.is_ok());
    let head = work.head().await.expect("head");
    assert!(head.sources_into(&on.id, WorkEdgeKind::On).is_empty());
}

/// A blocker's release pushes to the agent it held, once, by the declared
/// trigger, for each kind of blocker and each route it is released by.
#[tokio::test]
async fn a_blockers_release_pushes_to_the_agent_it_held() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    // An assignment finished by its assignee: in the same write.
    let first = card(&work, "first").await;
    let held_on = card(&work, "held").await;
    let blocker = assign(&work, &first, Some("b-an2"), Some(1), Vec::new()).await;
    let row = assign(
        &work,
        &held_on,
        Some("b-an1"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    let done = finish(&work, "b-an2", &blocker).await;
    let said = lines(&work, &held_on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    let then = now(&work, &held_on).await;
    assert_eq!(then.id, row.id);
    assert_eq!(
        then.record.offer.expect("pushed").cause,
        QueueTrigger::Released
    );
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Released);
    assert_eq!(
        event.source,
        Some(QueueEventSource {
            node: done.id.clone(),
            version: done.version,
        })
    );
    let head = work.head().await.expect("head");
    assert_eq!(
        head.version(&done.id).expect("row").window.snapshot_start,
        head.version(&said[0].id)
            .expect("line")
            .window
            .snapshot_start,
        "one write"
    );
    assert!(
        lines(&work, &first).await.is_empty(),
        "no line to the reporter"
    );

    // An assignment the orchestrator finishes.
    let first = card(&work, "first-orch").await;
    let held_on = card(&work, "held-orch").await;
    let blocker = assign(&work, &first, None, Some(1), Vec::new()).await;
    assign(
        &work,
        &held_on,
        Some("b-an3"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    rewrite(&work, &blocker, None, finished(), Vec::new())
        .await
        .expect("finished by orch");
    assert_eq!(lines(&work, &held_on).await.len(), 1);

    // A card, through any route that moves it, and a question: their write is
    // done, then the release is called. A second call writes nothing.
    let blocker = card(&work, "blocker-card").await;
    let held_on = card(&work, "held-card").await;
    assign(
        &work,
        &held_on,
        Some("b-an4"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    let early = work
        .queue_released(&blocker.id, "orch", given().rules())
        .await
        .expect("not released yet");
    assert!(early.is_empty(), "{early:?}");
    let moved = work
        .move_card(&blocker, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1);
    let again = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(lines(&work, &held_on).await.len(), 1);
    assert_eq!(
        event_of(&work, &lines(&work, &held_on).await[0])
            .await
            .source
            .expect("source")
            .node,
        moved.id
    );

    let asked_on = card(&work, "asked-on").await;
    let question = work
        .ask(
            &asked_on.id,
            NewQuestion {
                key: "which".to_owned(),
                author: orch(),
                title: "Which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("asked");
    let held_on = card(&work, "held-question").await;
    assign(
        &work,
        &held_on,
        Some("r0"),
        Some(1),
        vec![question.id.clone()],
    )
    .await;
    work.answer(&question, orch(), "this")
        .await
        .expect("answered");
    let pushed = work
        .queue_released(&question.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(lines(&work, &held_on).await.len(), 1);
}

/// One release pushes each agent it freed once, each to what it does next.
#[tokio::test]
async fn one_release_pushes_each_agent_its_own_next() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let blocker = card(&work, "blocker").await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    let c = card(&work, "c").await;
    assign(&work, &a, Some("b-an1"), Some(1), vec![blocker.id.clone()]).await;
    assign(&work, &b, Some("b-an1"), Some(2), vec![blocker.id.clone()]).await;
    assign(&work, &c, Some("b-an2"), Some(1), vec![blocker.id.clone()]).await;
    let moved = work
        .move_card(&blocker, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 2, "{pushed:?}");
    assert_eq!(lines(&work, &a).await.len(), 1);
    assert!(
        lines(&work, &b).await.is_empty(),
        "b-an1's lower-ranked work"
    );
    assert_eq!(lines(&work, &c).await.len(), 1);
    let head = work.head().await.expect("head");
    let start = |id: &NodeId| head.version(id).expect("row").window.snapshot_start;
    assert_eq!(
        start(&lines(&work, &a).await[0].id),
        start(&lines(&work, &c).await[0].id),
        "one write"
    );
}

/// The board's move hands over what its move released, reading the declared
/// row itself; an undeclared row pushes nothing and refuses no move.
#[tokio::test]
async fn a_board_move_pushes_what_it_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    let declared = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let make = |key: &'static str| {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: orch(),
                title: key.to_owned(),
                column: "ready".to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
    };
    let blocker = make("blocker").await.expect("card");
    let held_on = make("held").await.expect("card");
    let first_blocker = make("undeclared-blocker").await.expect("card");
    let first_held = make("undeclared-held").await.expect("card");
    assign(
        &work,
        &held_on,
        Some("b-an1"),
        Some(1),
        vec![blocker.id.clone()],
    )
    .await;
    assign(
        &work,
        &first_held,
        Some("b-an2"),
        Some(1),
        vec![first_blocker.id.clone()],
    )
    .await;

    let board = Board::new(&work, &settings);
    let moved = board
        .place_outcome(&first_blocker, &orch(), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.queue_push_failed, None);
    assert!(
        lines(&work, &first_held).await.is_empty(),
        "nothing declared"
    );

    settings.seed_default_board_queue().await.expect("seeded");
    let moved = board
        .place_outcome(&blocker, &orch(), "done", None)
        .await
        .expect("moved");
    assert!(moved.changed);
    assert_eq!(moved.queue_push_failed, None);
    let said = lines(&work, &held_on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    assert_eq!(
        event_of(&work, &said[0]).await.source.expect("source").node,
        blocker.id
    );

    let question_on = make("asked-on").await.expect("card");
    let question = work
        .ask(
            &question_on.id,
            NewQuestion {
                key: "q".to_owned(),
                author: orch(),
                title: "Q?".to_owned(),
                body: "q?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("asked");
    let held_q = make("held-q").await.expect("card");
    assign(
        &work,
        &held_q,
        Some("b-an3"),
        Some(1),
        vec![question.id.clone()],
    )
    .await;
    work.answer(&question, orch(), "this")
        .await
        .expect("answered");
    let pushed = board
        .release(&question.id, &orch())
        .await
        .expect("released");
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(lines(&work, &held_q).await.len(), 1);
}

/// A handover's line is thread activity, so a placed card it lands on leaves its
/// place for the top of its column, as any comment moves it. The
/// row alone moves nothing, and every other placed card keeps its place.
#[tokio::test]
async fn a_handover_moves_a_placed_card_and_no_neighbour() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    let declared = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let make = |key: &'static str| {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: orch(),
                title: key.to_owned(),
                column: "ready".to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
    };
    let a = make("a").await.expect("card");
    let b = make("b").await.expect("card");
    let c = make("c").await.expect("card");
    let shown =
        async || hylla_work::board_order(&work).await.expect("order").columns["ready"].clone();
    Board::new(&work, &settings)
        .place(&a, &orch(), "ready", Some(0))
        .await
        .expect("placed");
    assert_eq!(
        shown().await,
        [a.id.clone(), c.id.clone(), b.id.clone()],
        "control: every card placed"
    );

    assign(&work, &b, Some("b-an1"), Some(1), Vec::new()).await;
    assert_eq!(
        shown().await,
        [a.id.clone(), c.id.clone(), b.id.clone()],
        "the row alone moves nothing"
    );

    let parked = now(&work, &b).await;
    work.queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert_ne!(now(&work, &b).await.version, parked.version, "handed over");
    assert_eq!(
        shown().await,
        [b.id.clone(), a.id.clone(), c.id.clone()],
        "its card rose; its neighbours kept their order"
    );
}

/// The queue survives a restart: the offer and the next read are as they were.
#[tokio::test]
async fn an_offer_survives_a_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let offered = work
        .queue_available("b-an1", given().rules())
        .await
        .expect("available");
    drop(work);
    let reopened = open(&dir).await;
    let read = next_of(&reopened, "b-an1").await;
    assert_eq!(read, offered);
    assert_eq!(lines(&reopened, &on).await.len(), 1);
}

/// Changes the stored content of the open row `id`, as another build could have
/// written it. `change` is a SQL expression over `content`.
fn store_content(dir: &tempfile::TempDir, id: &str, change: &str) {
    let plain = rusqlite::Connection::open(dir.path().join("work.db")).expect("plain connection");
    let changed = plain
        .execute(
            &format!(
                "UPDATE nodes SET content = {change} WHERE node_id = ?1 AND {open}",
                open = open_sql("")
            ),
            [id],
        )
        .expect("write the row");
    assert_eq!(changed, 1, "{id}");
}

/// A row with a required field gone.
const MISSING_ITS_TIME: &str = "json_remove(content, '$.assignment.at')";

fn names_row(failed: &WorkError, row: &Assignment) {
    assert!(
        matches!(failed, WorkError::Corrupt { id, .. } if *id == row.id),
        "{failed:?}"
    );
}

/// A delete has no business in a row's content: a bad row on another card stops
/// nothing, and one on the card itself is still named as left. Reading the queue
/// stays loud and names the row.
#[tokio::test]
async fn a_bad_assignment_row_stops_no_delete_and_names_itself_on_a_queue_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let free = card(&work, "free").await;
    let doomed = card(&work, "doomed").await;
    let own_row = assign(&work, &doomed, Some("b-an1"), Some(1), Vec::new()).await;
    store_content(&dir, own_row.id.as_str(), MISSING_ITS_TIME);

    let deleted = work.delete_card(&free).await.expect("a delete of its own");
    assert_eq!(deleted.assignments_left, Vec::<NodeId>::new());
    let deleted = work.delete_card(&doomed).await.expect("a delete over it");
    assert_eq!(deleted.assignments_left, std::slice::from_ref(&own_row.id));

    let read = work
        .queue_next("b-an2", given().rules())
        .await
        .expect_err("a queue read is loud");
    names_row(&read, &own_row);
}

/// Duties on one card are found by their shared id start, and a card whose id
/// starts another's takes none of that other card's.
#[tokio::test]
async fn a_delete_names_every_duty_on_its_card_and_no_other_cards() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "shared").await;
    let longer = card(&work, "shared.longer").await;
    let duty = |act: &str| AssignmentSet {
        duty: Some(act.to_owned()),
        ..set_of(&on.id, Some("b-an1"), Some(1), waiting(), Vec::new())
    };
    let mut expected = Vec::new();
    for set in [duty("ship"), duty("publish")] {
        let row = work
            .assignment_set(set, None, quiet().rules(), &known(), &limits())
            .await
            .expect("written");
        expected.push(row.id);
    }
    expected.push(
        assign(&work, &on, Some("b-an2"), Some(2), Vec::new())
            .await
            .id,
    );
    expected.sort();
    let other = assign(&work, &longer, Some("b-an3"), Some(1), Vec::new()).await;

    let deleted = work.delete_card(&on).await.expect("deleted");
    assert_eq!(deleted.assignments_left, expected);
    assert!(!deleted.assignments_left.contains(&other.id));
}

/// One bad row stops no push: it hands over what it can, then says which row it
/// went without; and with nothing to hand over it still says, and writes nothing.
#[tokio::test]
async fn a_bad_assignment_row_stops_no_push_and_the_push_names_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings.seed_default_board_queue().await.expect("seeded");
    let bad_on = card(&work, "bad-on").await;
    let gate = card(&work, "gate").await;
    let held_on = card(&work, "held-on").await;
    let elsewhere = card(&work, "elsewhere").await;
    let bad = assign(&work, &bad_on, Some("b-an1"), Some(1), Vec::new()).await;
    let held = assign(
        &work,
        &held_on,
        Some("b-an2"),
        Some(1),
        vec![gate.id.clone()],
    )
    .await;
    store_content(&dir, bad.id.as_str(), MISSING_ITS_TIME);

    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    let failed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect_err("it names the row it went without");
    names_row(&failed, &bad);
    assert!(
        now(&work, &held_on).await.record.offer.is_some(),
        "the other agent got its work: {held:?}"
    );
    assert_eq!(lines(&work, &held_on).await.len(), 1);

    let mark = work.high_water().await.expect("mark");
    let moved = Board::new(&work, &settings)
        .place_outcome(&elsewhere, &orch(), "done", None)
        .await
        .expect("the move stands");
    assert!(moved.changed);
    let said = moved.queue_push_failed.expect("it says so");
    assert!(said.contains(bad.id.as_str()), "{said}");
    assert!(work.high_water().await.expect("mark") > mark, "the move");
    let mark = work.high_water().await.expect("mark");
    let failed = work
        .queue_released(&moved.card.id, "orch", given().rules())
        .await
        .expect_err("still named");
    names_row(&failed, &bad);
    assert_eq!(work.high_water().await.expect("mark"), mark, "no write");
}

/// A row, an offer and an event from a newer build, with fields this one does not
/// know, still read. A required field gone is still refused, naming the row.
#[tokio::test]
async fn a_row_from_a_newer_build_reads_and_one_missing_a_required_field_does_not() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "newer").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    let offer = row.record.offer.clone().expect("offered");
    store_content(
        &dir,
        row.id.as_str(),
        "json_set(json_set(content, '$.assignment.later', 'x'), '$.assignment.offer.later', 'x')",
    );
    store_content(
        &dir,
        offer.event.as_str(),
        "json_set(content, '$.queue_event.later', 'x')",
    );
    let source = QueueEventSource {
        node: row.id.clone(),
        version: row.version,
    };
    let mut wider = serde_json::to_value(&source).expect("json");
    wider["later"] = serde_json::json!("x");
    assert_eq!(
        serde_json::from_value::<QueueEventSource>(wider).expect("reads"),
        source
    );

    assert_eq!(now(&work, &on).await.record, row.record);
    assert!(matches!(next_of(&work, "b-an1").await, NextWork::Next(_)));
    work.queue_event(&offer.event, &given().sight)
        .await
        .expect("the event reads");

    for path in ["generation", "line", "event"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let on = card(&work, "gaps").await;
        let row = assign_live(&work, &on, "b-an1", 1).await;
        store_content(
            &dir,
            row.id.as_str(),
            &format!("json_remove(content, '$.assignment.offer.{path}')"),
        );
        let read = work
            .queue_next("b-an1", given().rules())
            .await
            .expect_err(path);
        names_row(&read, &row);
    }
}

/// A release touching no row writes nothing, even over a row an earlier write left
/// stopped with its offer unspent. The next release that does touch work spends it.
#[tokio::test]
async fn an_offer_left_on_stopped_work_waits_for_a_release_that_touches_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "stopped").await;
    let free = card(&work, "free").await;
    let gate = card(&work, "gate").await;
    let held_on = card(&work, "held-on").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    assign(
        &work,
        &held_on,
        Some("b-an2"),
        Some(1),
        vec![gate.id.clone()],
    )
    .await;
    work.move_card(&on, orch(), "backlog", &columns())
        .await
        .expect("moved with nothing told");

    let mark = work.high_water().await.expect("mark");
    let pushed = work
        .queue_released(&free.id, "orch", given().rules())
        .await
        .expect("nothing to do");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_eq!(work.high_water().await.expect("mark"), mark, "no write");
    assert_eq!(now(&work, &on).await.record.offer, row.record.offer);

    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert_eq!(now(&work, &on).await.record.offer, None, "spent");
}

async fn seeded_settings(dir: &tempfile::TempDir) -> SettingsDb {
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings.seed_default_board_queue().await.expect("seeded");
    settings
}

/// An archive is a stop the agent's read says, so it goes idle on it, and the
/// restore is what must tell it again. Said twice, a restore writes nothing.
#[tokio::test]
async fn an_archive_spends_the_offer_and_a_restore_tells_the_agent_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let on = card(&work, "parked").await;
    let row = assign_live(&work, &on, "b-an1", 1).await;
    assert!(row.record.offer.is_some(), "control: told once");
    let board = Board::new(&work, &settings);

    let archived = board
        .archive_outcome(&on, &orch(), true)
        .await
        .expect("archived");
    assert!(archived.changed);
    assert_eq!(archived.queue_push_failed, None);
    assert_eq!(now(&work, &on).await.record.offer, None, "spent");
    let read = next_of(&work, "b-an1").await;
    assert!(
        matches!(&read, NextWork::Waiting(rows) if matches!(&rows[0].1, QueueWait::Archived)),
        "{read:?}"
    );
    assert_eq!(lines(&work, &on).await.len(), 1, "a stop sends no line");

    let restored = board
        .archive_outcome(&archived.card, &orch(), false)
        .await
        .expect("restored");
    assert!(restored.changed);
    assert_eq!(restored.queue_push_failed, None);
    assert_eq!(lines(&work, &on).await.len(), 2, "told again");
    assert!(now(&work, &on).await.record.offer.is_some());

    let again = board
        .archive_outcome(&restored.card, &orch(), false)
        .await
        .expect("as asked already");
    assert!(!again.changed);
    assert_eq!(lines(&work, &on).await.len(), 2);
}

/// A blocker deleted is a stop the agent's read says. Its delete spends the offer,
/// so the write that stops naming it tells the agent again, for a card and for a
/// question that went with its card.
#[tokio::test]
async fn a_delete_spends_the_offer_it_stopped_so_clearing_it_tells_the_agent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let board = Board::new(&work, &settings);

    let gate = card_in(&work, "gate", "done").await;
    let asked_on = card(&work, "asked-on").await;
    let question = ask_on(&work, &asked_on, "gate-question").await;
    work.answer(&question, orch(), "this")
        .await
        .expect("answered");
    for (key, who, blocker, doomed) in [
        ("on-card", "b-an1", &gate.id, &gate.id),
        ("on-question", "b-an2", &question.id, &asked_on.id),
    ] {
        let on = card(&work, key).await;
        let row = assign_live(&work, &on, who, 1).await;
        let named = rewrite(&work, &row, Some(who), waiting(), vec![blocker.clone()])
            .await
            .expect("named");
        assert!(named.record.offer.is_some(), "control: it has finished");
        assert_eq!(lines(&work, &on).await.len(), 1);

        let doomed = work.node(doomed).await.expect("the card");
        let done = board.delete_card(&doomed).await.expect("deleted");
        assert_eq!(done.queue_push_failed, None, "{key}");
        assert_eq!(now(&work, &on).await.record.offer, None, "{key}: spent");
        let read = next_of(&work, who).await;
        assert!(matches!(&read, NextWork::Waiting(_)), "{key}: {read:?}");
        assert_eq!(lines(&work, &on).await.len(), 1, "{key}: no line yet");

        rewrite(
            &work,
            &now(&work, &on).await,
            Some(who),
            waiting(),
            Vec::new(),
        )
        .await
        .expect("cleared");
        assert_eq!(lines(&work, &on).await.len(), 2, "{key}: told again");
    }
}

/// An ended-holder mark as a row stores it.
const HOLDER_ENDED_MARK: &str = "json_set(content, '$.assignment.holder_ended', \
     json('{\"name\":\"b-an1\",\"ending\":\"end-1\",\"told\":[\"orch\"],\"orphaned\":false,\
     \"at\":\"2026-11-01T12:00:00Z\"}'))";

/// A duty `act` on `on` for `who`, under the shipped queue.
async fn duty_on(work: &WorkGraph, on: &WorkNode, act: &str, who: &str) -> Assignment {
    work.assignment_set(
        AssignmentSet {
            duty: Some(act.to_owned()),
            ..set_of(&on.id, Some(who), Some(1), waiting(), Vec::new())
        },
        None,
        given().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("written")
}

/// `row` as it stands now, by its card and duty, whether or not its card is there.
async fn now_of(work: &WorkGraph, row: &Assignment) -> Assignment {
    work.assignment(&row.record.card, row.record.duty.as_deref())
        .await
        .expect("read")
        .expect("kept")
}

/// The board's delete ends each duty on its card: each is kept as a new version in
/// the queue's finished state, written as the queue, and the answer names them.
#[tokio::test]
async fn the_boards_delete_ends_and_keeps_each_duty_on_its_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let on = card(&work, "doomed").await;
    let written = [
        duty_on(&work, &on, "ship", "b-an1").await,
        duty_on(&work, &on, "publish", "b-an2").await,
    ];
    let mut ids: Vec<NodeId> = written.iter().map(|row| row.id.clone()).collect();
    ids.sort();

    let doomed = work.node(&on.id).await.expect("the card");
    let done = Board::new(&work, &settings)
        .delete_card(&doomed)
        .await
        .expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.duties_ended, ids);
    assert_eq!(done.deleted.assignments_left, Vec::<NodeId>::new());
    let writer = given().queue.writes_as;
    for row in &written {
        let kept = now_of(&work, row).await;
        assert_eq!(kept.record.state, finished(), "{kept:?}");
        assert_ne!(kept.version, row.version, "a new version: {kept:?}");
        assert_eq!(kept.author.as_str(), writer, "{kept:?}");
        assert_eq!(kept.record.assignee, row.record.assignee, "{kept:?}");
        assert_eq!(kept.record.owner, row.record.owner, "{kept:?}");
        assert_eq!(kept.record.started_by, None, "{kept:?}");
        assert_eq!(kept.record.held_by, None, "{kept:?}");
        assert_eq!(kept.record.note, None, "{kept:?}");
    }
    assert_eq!(
        work.assignments().await.expect("all").len(),
        2,
        "nothing erased"
    );
}

/// A duty its card's delete ends releases what waits on it, as any finish does.
#[tokio::test]
async fn a_duty_its_cards_delete_ends_releases_what_waits_on_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let gate_on = card(&work, "gate-on").await;
    let gate = assign(&work, &gate_on, Some("b-an1"), Some(1), Vec::new()).await;
    let waits_on = card(&work, "waits-on").await;
    let waiting_row = work
        .assignment_set(
            set_of(
                &waits_on.id,
                Some("b-an2"),
                Some(1),
                waiting(),
                vec![gate.id.clone()],
            ),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    assert!(waiting_row.record.offer.is_none(), "control: held");
    assert!(lines(&work, &waits_on).await.is_empty(), "control: no line");

    let doomed = work.node(&gate_on.id).await.expect("the card");
    let done = Board::new(&work, &settings)
        .delete_card(&doomed)
        .await
        .expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.duties_ended, std::slice::from_ref(&gate.id));
    let freed = now(&work, &waits_on).await;
    assert!(freed.record.offer.is_some(), "{freed:?}");
    assert_eq!(lines(&work, &waits_on).await.len(), 1, "told once");
    let read = next_of(&work, "b-an2").await;
    assert!(
        matches!(&read, NextWork::Next(row) if row.id == waiting_row.id),
        "{read:?}"
    );
}

/// A told duty its card's delete ends hands its agent the next row, once, even one
/// told before it: the agent heard of the ended work last.
#[tokio::test]
async fn a_told_duty_its_cards_delete_ends_hands_its_agent_the_next_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let board = Board::new(&work, &settings);
    let lesser = card(&work, "lesser").await;
    let better = card(&work, "better").await;
    let next = assign_live(&work, &lesser, "b-an1", 5).await;
    let top = work
        .assignment_set(
            set_of(&better.id, Some("b-an1"), Some(1), waiting(), Vec::new()),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    assert!(top.record.offer.is_some(), "control: told");
    assert_eq!(lines(&work, &lesser).await.len(), 1, "control");

    let doomed = work.node(&better.id).await.expect("the card");
    let done = board.delete_card(&doomed).await.expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.duties_ended, std::slice::from_ref(&top.id));
    assert_eq!(now_of(&work, &top).await.record.state, finished());
    let said = lines(&work, &lesser).await;
    assert_eq!(said.len(), 2, "told again: {said:?}");
    let read = next_of(&work, "b-an1").await;
    assert!(
        matches!(&read, NextWork::Next(row) if row.id == next.id),
        "{read:?}"
    );
}

/// Archiving a card ends none of its duties: what each says stays as it was.
#[tokio::test]
async fn an_archive_ends_no_duty_on_its_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let on = card(&work, "parked").await;
    let gate = card(&work, "gate").await;
    let row = work
        .assignment_set(
            set_of(
                &on.id,
                Some("b-an1"),
                Some(1),
                waiting(),
                vec![gate.id.clone()],
            ),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    store_content(&dir, row.id.as_str(), HOLDER_ENDED_MARK);
    let row = now(&work, &on).await;
    assert!(row.record.holder_ended.is_some(), "control: {row:?}");

    let archived = Board::new(&work, &settings)
        .archive_outcome(&on, &orch(), true)
        .await
        .expect("archived");
    assert!(archived.changed);
    let after = now(&work, &on).await;
    assert_eq!(after.record.state, row.record.state, "{after:?}");
    assert_eq!(after.record.owner, row.record.owner, "{after:?}");
    assert_eq!(after.record.assignee, row.record.assignee, "{after:?}");
    assert_eq!(after.record.rank, row.record.rank, "{after:?}");
    assert_eq!(after.record.blocked_by, row.record.blocked_by, "{after:?}");
    assert_eq!(
        after.record.holder_ended, row.record.holder_ended,
        "{after:?}"
    );
}

/// A board with no queue declared has no finished state to end a duty in: the
/// board's delete ends none and names each as left.
#[tokio::test]
async fn with_no_queue_declared_the_boards_delete_ends_no_duty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    assert_eq!(
        settings.board_queue().await.expect("read"),
        None,
        "control: no queue"
    );
    let on = card(&work, "doomed").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;

    let doomed = work.node(&on.id).await.expect("the card");
    let done = Board::new(&work, &settings)
        .delete_card(&doomed)
        .await
        .expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.duties_ended, Vec::<NodeId>::new());
    assert_eq!(done.deleted.assignments_left, std::slice::from_ref(&row.id));
    assert_eq!(now(&work, &on).await.version, row.version, "not written");
}

/// A duty finished before its card's delete is left as it is: no new version, and
/// the delete names it neither as ended nor as left.
#[tokio::test]
async fn a_duty_finished_before_its_cards_delete_is_not_written_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let on = card(&work, "doomed").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let row = finish(&work, "b-an1", &row).await;

    let doomed = work.node(&on.id).await.expect("the card");
    let done = Board::new(&work, &settings)
        .delete_card(&doomed)
        .await
        .expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.duties_ended, Vec::<NodeId>::new());
    assert_eq!(done.deleted.assignments_left, Vec::<NodeId>::new());
    assert_eq!(now(&work, &on).await.version, row.version, "not written");
}

/// A duty marked as having lost its holder is ended like any other and keeps the
/// mark.
#[tokio::test]
async fn a_duty_whose_holder_ended_is_ended_and_keeps_the_mark() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let on = card(&work, "doomed").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    store_content(&dir, row.id.as_str(), HOLDER_ENDED_MARK);
    let marked = now(&work, &on).await;
    assert!(marked.record.holder_ended.is_some(), "control: {marked:?}");

    let doomed = work.node(&on.id).await.expect("the card");
    let done = Board::new(&work, &settings)
        .delete_card(&doomed)
        .await
        .expect("deleted");
    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.duties_ended, std::slice::from_ref(&row.id));
    let kept = now(&work, &on).await;
    assert_eq!(kept.record.state, finished(), "{kept:?}");
    assert_eq!(
        kept.record.holder_ended, marked.record.holder_ended,
        "{kept:?}"
    );
}

/// A row waiting on a bad row keeps no other agent from its work: its blocker is
/// counted, never named, and the push names the bad row once it has gone on.
#[tokio::test]
async fn a_row_blocked_by_a_bad_row_stops_no_other_agents_push() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let bad_on = card(&work, "bad-on").await;
    let waiting_on = card(&work, "waiting-on").await;
    let gate = card(&work, "gate").await;
    let held_on = card(&work, "held-on").await;
    let bad = assign(&work, &bad_on, Some("b-an1"), Some(1), Vec::new()).await;
    let bad = finish(&work, "b-an1", &bad).await;
    let offered = work
        .assignment_set(
            set_of(
                &waiting_on.id,
                Some("b-an2"),
                Some(1),
                waiting(),
                vec![bad.id.clone()],
            ),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    assert!(offered.record.offer.is_some(), "control: it has finished");
    assign(
        &work,
        &held_on,
        Some("b-an3"),
        Some(1),
        vec![gate.id.clone()],
    )
    .await;
    store_content(&dir, bad.id.as_str(), MISSING_ITS_TIME);

    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    let failed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect_err("it names the row it went without");
    names_row(&failed, &bad);
    assert_eq!(lines(&work, &held_on).await.len(), 1, "the other agent's");
    assert!(now(&work, &held_on).await.record.offer.is_some());
    assert_eq!(
        now(&work, &waiting_on).await.record.offer,
        None,
        "a bad row cannot say it finished"
    );
}

/// Makes a card row no build can read, so that [`REPAIRED`] gives it back.
const UNREADABLE: &str = "'x' || content";

/// What [`UNREADABLE`] did, undone.
const REPAIRED: &str = "substr(content, 2)";

/// The offer `id`'s row holds now, read from that row alone.
async fn offer_on(work: &WorkGraph, id: &NodeId) -> Option<hylla_work::QueueOffer> {
    let node = work.node(id).await.expect("the row reads");
    node.assignment.expect("an assignment").offer
}

/// One card row that cannot be read stops no queue push. A push for work that
/// does not touch it hands that work over and tells its agent. A row waiting on
/// it is not handed over, since that card cannot say it finished, and a told
/// row waiting on it, or standing on it, keeps its offer as it stands: nothing
/// is written for it. A read of the queue stays loud. Repaired, the waiting row
/// is handed over as before.
#[tokio::test]
async fn a_card_row_that_cannot_be_read_stops_no_push_and_releases_nothing_on_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gone_bad = card_in(&work, "gone-bad", "done").await;
    let own_bad = card(&work, "own-bad").await;
    let gate = card(&work, "gate").await;
    let held_on = card(&work, "held-on").await;
    let told_on = card(&work, "told-on").await;
    let waits_on = card(&work, "waits-on").await;
    let next_on = card(&work, "next-on").await;

    let held = assign(
        &work,
        &held_on,
        Some("b-an2"),
        Some(1),
        vec![gate.id.clone()],
    )
    .await;
    let told = work
        .assignment_set(
            set_of(
                &told_on.id,
                Some("b-an1"),
                Some(1),
                waiting(),
                vec![gone_bad.id.clone()],
            ),
            None,
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    assert!(
        told.record.offer.is_some(),
        "control: its blocker has finished"
    );
    let own = assign_live(&work, &own_bad, "b-an4", 1).await;
    assert!(own.record.offer.is_some(), "control: told");
    let waits = assign(
        &work,
        &waits_on,
        Some("b-an3"),
        Some(1),
        vec![gone_bad.id.clone()],
    )
    .await;
    let next = assign(
        &work,
        &next_on,
        Some("b-an3"),
        Some(2),
        vec![gate.id.clone()],
    )
    .await;
    store_content(&dir, gone_bad.id.as_str(), UNREADABLE);
    store_content(&dir, own_bad.id.as_str(), UNREADABLE);
    work.node(&gone_bad.id)
        .await
        .expect_err("control: the card no longer reads");
    work.node(&own_bad.id)
        .await
        .expect_err("control: the card no longer reads");

    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("a card that cannot be read fails no push");
    let pushed: BTreeSet<NodeId> = pushed.into_iter().map(|row| row.id).collect();
    assert_eq!(pushed, BTreeSet::from([held.id.clone(), next.id.clone()]));
    assert!(
        offer_on(&work, &held.id).await.is_some(),
        "the other agent's work"
    );
    assert_eq!(lines(&work, &held_on).await.len(), 1, "and its line");
    assert!(
        offer_on(&work, &next.id).await.is_some(),
        "its agent's free work"
    );
    assert_eq!(offer_on(&work, &waits.id).await, None, "not released");
    assert_eq!(lines(&work, &waits_on).await.len(), 0, "and no line");
    assert_eq!(
        offer_on(&work, &told.id).await,
        told.record.offer,
        "a told row on it is left as it stands"
    );
    assert_eq!(
        offer_on(&work, &own.id).await,
        own.record.offer,
        "a told row on a card that cannot be read is left as it stands"
    );
    work.queue_next("b-an3", given().rules())
        .await
        .expect_err("a read of the queue stays loud");

    store_content(&dir, gone_bad.id.as_str(), REPAIRED);
    store_content(&dir, own_bad.id.as_str(), REPAIRED);
    work.node(&gone_bad.id).await.expect("control: repaired");
    let freed = work
        .queue_available("b-an3", given().rules())
        .await
        .expect("available");
    assert_eq!(next_id(&freed), &waits.id, "released as before");
    assert!(offer_on(&work, &waits.id).await.is_some());
    assert_eq!(lines(&work, &waits_on).await.len(), 1, "told now");
}

/// A row begun or told on a card that cannot be read may still be in its
/// agent's hands, so no push hands that agent more work: neither the release of
/// what its next row waits on, nor its own word that it is free. Another
/// agent's write still lands. Repaired, the begun row is its current work and
/// the told row its next, so nothing more is handed over then either.
#[tokio::test]
async fn work_in_hand_on_a_card_that_cannot_be_read_holds_back_more_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let run_bad = card(&work, "run-bad").await;
    let told_bad = card(&work, "told-bad").await;
    let gate = card(&work, "gate").await;
    let after_run = card(&work, "after-run").await;
    let after_told = card(&work, "after-told").await;
    let fresh = card(&work, "fresh").await;

    let running = assign_live(&work, &run_bad, "b-an2", 1).await;
    let running = start(&work, "b-an2", &running).await;
    let told = assign_live(&work, &told_bad, "b-an3", 1).await;
    assert!(told.record.offer.is_some(), "control: told");
    let later_run = assign(
        &work,
        &after_run,
        Some("b-an2"),
        Some(2),
        vec![gate.id.clone()],
    )
    .await;
    let later_told = assign(
        &work,
        &after_told,
        Some("b-an3"),
        Some(2),
        vec![gate.id.clone()],
    )
    .await;
    store_content(&dir, run_bad.id.as_str(), UNREADABLE);
    store_content(&dir, told_bad.id.as_str(), UNREADABLE);
    work.node(&run_bad.id)
        .await
        .expect_err("control: the card no longer reads");

    let other = assign_live(&work, &fresh, "b-an4", 1).await;
    assert!(other.record.offer.is_some(), "another agent's write lands");
    assert_eq!(lines(&work, &fresh).await.len(), 1, "and tells it");

    let moved = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("a card that cannot be read fails no push");
    assert!(pushed.is_empty(), "nothing handed over: {pushed:?}");
    for who in ["b-an2", "b-an3"] {
        let free = work
            .queue_available(who, given().rules())
            .await
            .expect("a card that cannot be read fails no push");
        assert!(matches!(free, NextWork::Waiting(_)), "{who}: {free:?}");
    }
    for (row, on) in [(&later_run, &after_run), (&later_told, &after_told)] {
        assert_eq!(offer_on(&work, &row.id).await, None, "not handed over");
        assert!(lines(&work, on).await.is_empty(), "and no line");
    }
    assert_eq!(offer_on(&work, &running.id).await, running.record.offer);
    assert_eq!(offer_on(&work, &told.id).await, told.record.offer);

    store_content(&dir, run_bad.id.as_str(), REPAIRED);
    store_content(&dir, told_bad.id.as_str(), REPAIRED);
    let current = work
        .queue_available("b-an2", given().rules())
        .await
        .expect("available");
    assert!(
        matches!(&current, NextWork::Current(row) if row.id == running.id),
        "control: {current:?}"
    );
    let next = work
        .queue_available("b-an3", given().rules())
        .await
        .expect("available");
    assert!(
        matches!(&next, NextWork::Next(row) if row.id == told.id),
        "control: {next:?}"
    );
    for (row, on) in [(&later_run, &after_run), (&later_told, &after_told)] {
        assert_eq!(offer_on(&work, &row.id).await, None, "control: still not");
        assert!(lines(&work, on).await.is_empty());
    }
}

/// Aliases can make the queue's writer and holder one name with no write of either
/// row refusing it: an alias landing first, then the seed. The holder would hear
/// nothing, so every push says so, whichever came first, and the write stands.
#[tokio::test]
async fn a_queue_its_aliases_make_deaf_says_so_on_every_push_however_it_landed() {
    let collapse = BoardAliases {
        aliases: BTreeMap::from([("queue".to_owned(), "orch".to_owned())]),
    };
    for seed_first in [true, false] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        let settings = SettingsDb::open(root.join("settings.db"))
            .await
            .expect("settings.db");
        if seed_first {
            settings.seed_default_board_queue().await.expect("seeded");
            settings
                .setting_set(
                    hylla_settings::BOARD_ALIASES_KEY,
                    &serde_json::json!({"aliases": {"queue": "orch"}}),
                )
                .await
                .expect("the row, as no alias write would take it");
        } else {
            settings
                .board_aliases_set(&dir.path().join("board-sessions"), &collapse)
                .await
                .expect("nothing to collapse yet");
            settings.seed_default_board_queue().await.expect("seeded");
        }
        let on = card(&work, "work").await;
        let board = Board::new(&work, &settings);
        let refused = board
            .release(&on.id, &orch())
            .await
            .expect_err("deaf holder");
        assert!(
            refused.to_string().contains("mean one name"),
            "{seed_first}: {refused}"
        );
        let moved = board
            .place_outcome(&on, &orch(), "done", None)
            .await
            .expect("the move stands");
        assert!(moved.changed, "{seed_first}");
        let said = moved.queue_push_failed.expect("it says so");
        assert!(said.contains("mean one name"), "{seed_first}: {said}");
    }
}

/// A line is read by agents, so whichever write sends it goes by what an agent sees:
/// work on a card gone private is not what its agent goes on to, for every kind of
/// write. With the column public, the same writes tell of that card, the control.
#[tokio::test]
async fn no_line_lands_on_a_private_card() {
    for hidden in [true, false] {
        for writer in ["available", "report", "assign", "release"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = open(&dir).await;
            let lesser = card_in(&work, "lesser", "running").await;
            let better = card_in(&work, "better", "running").await;
            assign_live(&work, &lesser, "b-an1", 5).await;
            let top = assign_live(&work, &better, "b-an1", 2).await;
            assert!(top.record.offer.is_some(), "control: {top:?}");
            let secret = card(&work, "secret-work").await;
            assign(&work, &secret, Some("b-an1"), Some(1), Vec::new()).await;
            let own = card_in(&work, "own", "running").await;
            let own_row = assign_live(&work, &own, "b-an2", 1).await;
            let gate = card_in(&work, "gate", "running").await;
            let waits_on = card_in(&work, "waits-on", "running").await;
            assign(
                &work,
                &waits_on,
                Some("b-an3"),
                Some(1),
                vec![gate.id.clone()],
            )
            .await;
            work.move_card(&better, orch(), "backlog", &columns())
                .await
                .expect("moved");

            let by = if hidden { hiding("ready") } else { given() };
            match writer {
                "available" => {
                    work.queue_available("b-an2", by.rules())
                        .await
                        .expect("available");
                }
                "report" => {
                    work.assignment_report(
                        "b-an2",
                        &own_row.id,
                        own_row.version,
                        &active(),
                        None,
                        by.rules(),
                        &limits(),
                    )
                    .await
                    .expect("reported");
                }
                "assign" => {
                    let other = card_in(&work, "other", "running").await;
                    work.assignment_set(
                        set_of(&other.id, Some("b-an4"), Some(1), waiting(), Vec::new()),
                        None,
                        by.rules(),
                        &known(),
                        &limits(),
                    )
                    .await
                    .expect("assigned");
                }
                _ => {
                    let done = work
                        .move_card(&gate, orch(), "done", &columns())
                        .await
                        .expect("moved");
                    work.queue_released(&done.id, "orch", by.rules())
                        .await
                        .expect("released");
                }
            }

            let on_secret = lines(&work, &secret).await;
            let on_lesser = lines(&work, &lesser).await;
            if hidden {
                assert!(on_secret.is_empty(), "{writer}: {on_secret:?}");
                assert_eq!(on_lesser.len(), 2, "{writer}: told again: {on_lesser:?}");
                assert!(
                    on_lesser.iter().all(|l| !l.body.contains("secret-work")),
                    "{writer}: {on_lesser:?}"
                );
            } else {
                assert_eq!(on_secret.len(), 1, "{writer}: control: {on_secret:?}");
                assert_eq!(on_lesser.len(), 1, "{writer}: control: {on_lesser:?}");
            }
        }
    }
}

/// A queue write says what to send to agents, so a person's sight, which sees every
/// card, is refused before anything lands. An agent's passes, the control.
#[tokio::test]
async fn a_queue_write_refuses_a_person_sight() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let person = Given {
        sight: Sight::person(),
        ..given()
    };

    let set = work
        .assignment_set(
            set_of(&on.id, Some("b-an1"), Some(2), waiting(), Vec::new()),
            Some(row.version),
            person.rules(),
            &known(),
            &limits(),
        )
        .await;
    assert!(
        matches!(
            &set,
            Err(AssignmentError::Work(WorkError::BadAssignment { .. }))
        ),
        "{set:?}"
    );
    let reported = work
        .assignment_report(
            "b-an1",
            &row.id,
            row.version,
            &active(),
            None,
            person.rules(),
            &limits(),
        )
        .await;
    assert!(
        matches!(&reported, Err(WorkError::BadAssignment { .. })),
        "{reported:?}"
    );
    let available = work.queue_available("b-an1", person.rules()).await;
    assert!(
        matches!(&available, Err(WorkError::BadAssignment { .. })),
        "{available:?}"
    );
    let released = work.queue_released(&on.id, "orch", person.rules()).await;
    assert!(
        matches!(&released, Err(WorkError::BadAssignment { .. })),
        "{released:?}"
    );
    assert_eq!(now(&work, &on).await.version, row.version, "wrote nothing");
    assert!(lines(&work, &on).await.is_empty(), "wrote nothing");

    work.queue_available("b-an1", given().rules())
        .await
        .expect("the control");
    assert_eq!(lines(&work, &on).await.len(), 1, "the control");
}

/// An event's source id embeds its card's key, so a read gives it only to who may
/// see that card now: shown while public, withheld once private, and withheld once
/// gone, when nothing left proves it was not private.
#[tokio::test]
async fn a_queue_event_read_never_names_a_private_source() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gate = card(&work, "secret-gate").await;
    let waits = card(&work, "waits").await;
    assign(&work, &waits, Some("b-an1"), Some(1), vec![gate.id.clone()]).await;
    let done = work
        .move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&done.id, "orch", given().rules())
        .await
        .expect("released");
    let offer = now(&work, &waits).await.record.offer.expect("offered");

    let public = work
        .queue_event(&offer.event, &given().sight)
        .await
        .expect("the event");
    assert_eq!(public.source.expect("the control").node, done.id);
    let private = work
        .queue_event(&offer.event, &hiding("done").sight)
        .await
        .expect("the event");
    assert_eq!(private.source, None);
    assert_eq!(private.trigger, QueueTrigger::Released, "the rest reads");
    assert!(
        !format!("{private:?}").contains("secret-gate"),
        "{private:?}"
    );

    work.delete_card(&done).await.expect("deleted");
    let gone = work
        .queue_event(&offer.event, &given().sight)
        .await
        .expect("the event");
    assert_eq!(gone.source, None);
}

/// A row written while its card was out of the writer's sight gets no line from that
/// write, and a later read by a sight taking it in writes nothing either: its line
/// waits for its assignee's next event. A real flip of a column is
/// [`a_real_column_flip_writes_nothing_and_sends_nothing`].
#[tokio::test]
async fn a_row_out_of_a_writers_sight_waits_for_the_next_event() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "was-private").await;
    let hidden = hiding("ready");
    let row = work
        .assignment_set(
            set_of(&on.id, Some("b-an1"), Some(1), waiting(), Vec::new()),
            None,
            hidden.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    assert!(row.record.offer.is_none(), "out of sight: {row:?}");
    assert!(lines(&work, &on).await.is_empty(), "control");

    let read = next_of(&work, "b-an1").await;
    assert_eq!(next_id(&read), &row.id, "reads at once");
    assert_eq!(now(&work, &on).await.version, row.version, "wrote nothing");
    assert!(lines(&work, &on).await.is_empty(), "sent nothing");

    work.queue_available("b-an1", given().rules())
        .await
        .expect("available");
    assert_eq!(lines(&work, &on).await.len(), 1, "its next event");
}

/// A row whose assignee has come to mean the queue's own name can never get a line,
/// and that is the row's defect alone: it stays that assignee's, and no one else's
/// write fails over it. Only that name asking for work itself still fails loud.
#[tokio::test]
async fn a_row_the_queues_name_holds_stops_no_one_else() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut renamed = given();
    renamed.queue.writes_as = "b-an1".to_owned();

    let stopped = card(&work, "stopped").await;
    assign_live(&work, &stopped, "b-an1", 1).await;
    let moved = work
        .move_card(&stopped, orch(), "backlog", &columns())
        .await
        .expect("moved");
    let pushed = work
        .queue_released(&moved.id, "orch", renamed.rules())
        .await
        .expect("a release stands");
    assert!(pushed.is_empty(), "{pushed:?}");
    assert_eq!(now(&work, &stopped).await.record.offer, None, "spent");
    assert_eq!(
        told_on(&work, &stopped, "b-an1").await.len(),
        1,
        "no second line, by whatever name it would be written"
    );

    let theirs = card(&work, "theirs").await;
    let row = assign(&work, &theirs, Some("b-an2"), Some(1), Vec::new()).await;
    let free = work
        .queue_available("b-an2", renamed.rules())
        .await
        .expect("another's available stands");
    assert_eq!(next_id(&free), &row.id);
    let handed = now(&work, &theirs).await;
    assert!(handed.record.offer.is_some(), "{handed:?}");
    work.assignment_report(
        "b-an2",
        &handed.id,
        handed.version,
        &active(),
        None,
        renamed.rules(),
        &limits(),
    )
    .await
    .expect("another's report stands");

    let moving = card(&work, "moving").await;
    let told = assign_live(&work, &moving, "b-an1", 1).await;
    assert!(told.record.offer.is_some(), "control: {told:?}");
    work.assignment_set(
        set_of(&moving.id, Some("b-an3"), Some(1), waiting(), Vec::new()),
        Some(told.version),
        renamed.rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("a reassign stands");
    let head = work.head().await.expect("head");
    let to_old: Vec<WorkNode> = head
        .sources_into(&moving.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| node.kind == WorkNodeKind::Comment && node.to == ["b-an1"])
        .collect();
    assert_eq!(to_old.len(), 1, "only the first line: {to_old:?}");

    let finishing = card(&work, "finishing").await;
    let open_row = assign_live(&work, &finishing, "b-an1", 1).await;
    work.assignment_set(
        set_of(
            &finishing.id,
            Some("b-an1"),
            Some(1),
            finished(),
            Vec::new(),
        ),
        Some(open_row.version),
        renamed.rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("orch's finish stands");

    work.queue_next("b-an1", renamed.rules())
        .await
        .expect("its row still reads");
}

/// Work its holder is running that stops tells that session once, and only that:
/// whether it was started by a report or handed over running, the line is no handover
/// of next work. A replay sends nothing, and a real new stop sends again.
#[tokio::test]
async fn a_stopped_started_row_tells_its_holder_once() {
    for how in ["started", "handed over running"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let doing = card(&work, "doing").await;
        let later = card(&work, "later").await;
        let next = assign(&work, &later, Some("b-an1"), Some(5), Vec::new()).await;
        let row = if how == "started" {
            let row = assign(&work, &doing, Some("b-an1"), Some(1), Vec::new()).await;
            start(&work, "b-an1", &row).await
        } else {
            let row = work
                .assignment_set(
                    set_of(&doing.id, Some("b-an1"), Some(1), active(), Vec::new()),
                    None,
                    given().rules(),
                    &known(),
                    &limits(),
                )
                .await
                .expect("set running");
            assert!(row.record.offer.is_some(), "control: {row:?}");
            row
        };
        assert!(stop_lines(&work).await.is_empty(), "{how}: control");

        let moved = work
            .move_card(&doing, orch(), "backlog", &columns())
            .await
            .expect("moved");
        let pushed = work
            .queue_released(&moved.id, "orch", given().rules())
            .await
            .expect("released");
        assert_eq!(pushed.len(), 1, "{how}: next work alone: {pushed:?}");
        assert_eq!(pushed[0].id, next.id, "{how}");

        let said = stop_lines(&work).await;
        assert_eq!(said.len(), 1, "{how}: {said:?}");
        assert_eq!(said[0].to, ["b-an1"], "{how}");
        assert!(said[0].body.contains(row.id.as_str()), "{}", said[0].body);
        assert!(said[0].body.contains("Title of doing"), "{}", said[0].body);
        assert!(said[0].body.contains("backlog"), "{}", said[0].body);
        assert!(!said[0].body.contains("Some("), "{}", said[0].body);
        assert!(said[0].body.contains("tells orch"), "{}", said[0].body);
        let offer = now(&work, &later).await.record.offer.expect("offered");
        assert_ne!(offer.line, said[0].id, "{how}: no push of next work");
        assert_eq!(now(&work, &doing).await.record.offer, None, "{how}");

        let again = work
            .queue_released(&moved.id, "orch", given().rules())
            .await
            .expect("released");
        assert!(again.is_empty(), "{how}: {again:?}");
        assert_eq!(stop_lines(&work).await.len(), 1, "{how}: a replay");

        let back = work
            .move_card(&moved, orch(), "ready", &columns())
            .await
            .expect("moved back");
        work.queue_released(&back.id, "orch", given().rules())
            .await
            .expect("released");
        assert_eq!(stop_lines(&work).await.len(), 1, "{how}: no stop yet");
        let away = work
            .move_card(&back, orch(), "backlog", &columns())
            .await
            .expect("moved away");
        work.queue_released(&away.id, "orch", given().rules())
            .await
            .expect("released");
        assert_eq!(stop_lines(&work).await.len(), 2, "{how}: a new stop");
    }
}

/// A line sits on its card, so a card private or gone takes none, and what its holder
/// knows comes from its next read. The stop is still spent, and nothing names the card.
#[tokio::test]
async fn a_stop_line_needs_a_visible_card() {
    for fate in ["private", "deleted"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let (on, _) = started_on(&work, "secret-work", "b-an1").await;
        if fate == "private" {
            let hidden = work
                .move_card(&on, orch(), "secret", &columns())
                .await
                .expect("moved");
            work.queue_released(&hidden.id, "orch", hiding("secret").rules())
                .await
                .expect("released");
        } else {
            work.delete_card(&on).await.expect("deleted");
            work.queue_released(&on.id, "orch", given().rules())
                .await
                .expect("released");
        }
        assert!(stop_lines(&work).await.is_empty(), "{fate}");
        let head = work.head().await.expect("head");
        for id in head.ids_of(WorkNodeKind::Comment) {
            let body = head.node(&id).expect("node").body;
            assert!(!body.contains("secret-work"), "{fate}: {body}");
        }
        let settled = work
            .assignments()
            .await
            .expect("all")
            .pop()
            .expect("its row");
        assert_eq!(settled.record.started_by, None, "{fate}: spent");
    }
}

/// The stop line goes under the declared event: undeclared, the stop is spent and
/// nothing is sent, and saying the release again sends nothing later.
#[tokio::test]
async fn a_stop_line_is_not_sent_when_released_is_undeclared() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (on, _) = started_on(&work, "doing", "b-an1").await;
    let mut less = given();
    less.queue.triggers.retain(|t| *t != QueueTrigger::Released);
    let moved = work
        .move_card(&on, orch(), "backlog", &columns())
        .await
        .expect("moved");
    work.queue_released(&moved.id, "orch", less.rules())
        .await
        .expect("released");
    assert!(stop_lines(&work).await.is_empty());
    assert_eq!(now(&work, &on).await.record.started_by, None, "spent");

    work.queue_released(&moved.id, "orch", given().rules())
        .await
        .expect("released");
    assert!(stop_lines(&work).await.is_empty(), "already spent");
}

/// A holder that has come to mean the queue's own name could never read the line, so
/// none is written, and the write stands.
#[tokio::test]
async fn a_stop_line_skips_the_queues_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (on, _) = started_on(&work, "doing", "b-an1").await;
    let mut renamed = given();
    renamed.queue.writes_as = "b-an1".to_owned();
    let moved = work
        .move_card(&on, orch(), "backlog", &columns())
        .await
        .expect("moved");
    work.queue_released(&moved.id, "orch", renamed.rules())
        .await
        .expect("the release stands");
    assert!(stop_lines(&work).await.is_empty());
    assert_eq!(now(&work, &on).await.record.started_by, None, "spent");
}

/// The holder writing a stop or a finish over running work stops it as surely as a
/// move does, and settling cannot see it, since the row no longer runs. An assignee's
/// own word, a row not yet begun and a reassign each say nothing of a stop.
#[tokio::test]
async fn an_orch_hold_over_started_work_tells_its_holder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    let (on_hold, started) = started_on(&work, "hold", "b-an1").await;
    let hold = rewrite(&work, &started, Some("b-an1"), held(), Vec::new())
        .await
        .expect("held");
    let said = stop_lines(&work).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    assert!(said[0].body.contains(&held()), "{}", said[0].body);
    rewrite(&work, &hold, Some("b-an1"), held(), Vec::new())
        .await
        .expect("held again");
    assert_eq!(stop_lines(&work).await.len(), 1, "a replay");
    assert_eq!(lines(&work, &on_hold).await.len(), 1);

    let (_, started) = started_on(&work, "finish", "b-an2").await;
    rewrite(&work, &started, Some("b-an2"), finished(), Vec::new())
        .await
        .expect("finished");
    let said = stop_lines(&work).await;
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().any(|l| l.to == ["b-an2"]), "{said:?}");

    let (_, own) = started_on(&work, "own", "b-an3").await;
    report(&work, "b-an3", &own, held(), Some("waits on the disk"))
        .await
        .expect("its own stop");
    assert_eq!(stop_lines(&work).await.len(), 2, "its own word");

    let unbegun = card(&work, "unbegun").await;
    let told = assign_live(&work, &unbegun, "b-an4", 1).await;
    assert!(told.record.offer.is_some(), "control: {told:?}");
    rewrite(&work, &told, Some("b-an4"), held(), Vec::new())
        .await
        .expect("held");
    assert_eq!(stop_lines(&work).await.len(), 2, "not begun");

    let (on_moved, started) = started_on(&work, "reassigned", "r0").await;
    rewrite(&work, &started, Some("r1"), active(), Vec::new())
        .await
        .expect("reassigned");
    assert_eq!(stop_lines(&work).await.len(), 2, "the other line says it");
    let said = lines(&work, &on_moved).await;
    assert!(
        said.iter()
            .any(|l| l.to == ["r0"] && l.body.contains("no longer yours")),
        "{said:?}"
    );

    let mine = card(&work, "mine").await;
    let mut named = known();
    named.push("orch".to_owned());
    let row = work
        .assignment_set(
            set_of(&mine.id, Some("orch"), Some(1), waiting(), Vec::new()),
            None,
            quiet().rules(),
            &named,
            &limits(),
        )
        .await
        .expect("orch's own row");
    let started = start(&work, "orch", &row).await;
    work.assignment_set(
        set_of(&mine.id, Some("orch"), Some(1), held(), Vec::new()),
        Some(started.version),
        given().rules(),
        &named,
        &limits(),
    )
    .await
    .expect("orch stops its own");
    assert_eq!(stop_lines(&work).await.len(), 2, "its writer's own stop");
}

/// A session named the queue's writer holding a stopped row and a free unoffered one
/// is truly owed work, and no line can reach it. Neither orch's release nor another
/// session's assignment fails over that, and it gets nothing. Under a writer that is
/// not its name, the same writes tell it, the control.
#[tokio::test]
async fn work_truly_owed_to_the_queues_name_fails_no_one_elses_write() {
    for writer in ["release", "assign"] {
        for deaf in [true, false] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = open(&dir).await;
            let mut rules = given();
            if deaf {
                rules.queue.writes_as = "b-an1".to_owned();
            }
            let stopped = card(&work, "stopped").await;
            assign_live(&work, &stopped, "b-an1", 1).await;
            let owed = card(&work, "owed").await;
            assign(&work, &owed, Some("b-an1"), Some(2), Vec::new()).await;
            work.move_card(&stopped, orch(), "backlog", &columns())
                .await
                .expect("moved");

            if writer == "release" {
                work.queue_released(&stopped.id, "orch", rules.rules())
                    .await
                    .expect("orch's release stands");
            } else {
                let theirs = card(&work, "theirs").await;
                work.assignment_set(
                    set_of(&theirs.id, Some("b-an2"), Some(1), waiting(), Vec::new()),
                    None,
                    rules.rules(),
                    &known(),
                    &limits(),
                )
                .await
                .expect("the other session's assignment stands");
            }

            let what = format!("{writer}, deaf {deaf}");
            let row = now(&work, &owed).await;
            assert_eq!(row.record.offer.is_none(), deaf, "{what}: {row:?}");
            assert_eq!(
                told_on(&work, &owed, "b-an1").await.len(),
                usize::from(!deaf),
                "{what}"
            );
            assert_eq!(
                now(&work, &stopped).await.record.offer,
                None,
                "{what}: spent"
            );
        }
    }
}

/// That name asking for its own work fails loud only when a line would have carried
/// some: with its event undeclared, or with nothing owed, the call just answers.
#[tokio::test]
async fn the_queues_own_name_asking_fails_only_when_a_line_was_owed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let renamed = || {
        let mut named = given();
        named.queue.writes_as = "b-an1".to_owned();
        named
    };

    let mut undeclared = renamed();
    undeclared
        .queue
        .triggers
        .retain(|t| *t != QueueTrigger::Available);
    work.queue_available("b-an1", undeclared.rules())
        .await
        .expect("no event, so no refusal");
    let refused = work.queue_available("b-an1", renamed().rules()).await;
    assert!(
        matches!(refused, Err(WorkError::BadAssignment { .. })),
        "{refused:?}"
    );
    assert_eq!(now(&work, &on).await.version, row.version, "wrote nothing");

    rewrite(&work, &row, Some("b-an1"), held(), Vec::new())
        .await
        .expect("held");
    work.queue_available("b-an1", renamed().rules())
        .await
        .expect("nothing owed, so no refusal");
    assert!(told_on(&work, &on, "b-an1").await.is_empty());
}

/// A stop written over running work on a card now private takes no line, since the
/// line would land where agents read and name that card. On a public card the same
/// writes send one, the control.
#[tokio::test]
async fn an_orch_stop_over_a_private_card_sends_no_line() {
    for state in [held(), finished(), waiting()] {
        for hidden in [true, false] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = open(&dir).await;
            let (on, started) = started_on(&work, "secret-work", "b-an1").await;
            let by = if hidden { hiding("ready") } else { given() };
            work.assignment_set(
                set_of(&on.id, Some("b-an1"), Some(1), state.clone(), Vec::new()),
                Some(started.version),
                by.rules(),
                &known(),
                &limits(),
            )
            .await
            .expect("the write stands");
            let said = stop_lines(&work).await;
            assert_eq!(said.len(), usize::from(!hidden), "{state}: {said:?}");
            if hidden {
                let head = work.head().await.expect("head");
                for id in head.ids_of(WorkNodeKind::Comment) {
                    let body = head.node(&id).expect("node").body;
                    assert!(!body.contains("secret-work"), "{state}: {body}");
                }
            }
        }
    }
}

/// A move that stopped a row already told its holder and spent the stop, so a write
/// taking that row out of its active state afterwards says nothing more.
#[tokio::test]
async fn a_stop_already_spent_is_not_said_again() {
    for state in [held(), finished(), waiting()] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let (on, _) = started_on(&work, "doing", "b-an1").await;
        let moved = work
            .move_card(&on, orch(), "backlog", &columns())
            .await
            .expect("moved");
        work.queue_released(&moved.id, "orch", given().rules())
            .await
            .expect("released");
        assert_eq!(stop_lines(&work).await.len(), 1, "{state}: control");
        let settled = now(&work, &on).await;
        assert_eq!(settled.record.state, active(), "{state}: {settled:?}");
        assert_eq!(settled.record.offer, None, "{state}: {settled:?}");
        assert_eq!(settled.record.started_by, None, "{state}: {settled:?}");

        rewrite(&work, &settled, Some("b-an1"), state.clone(), Vec::new())
            .await
            .expect("written");
        assert_eq!(stop_lines(&work).await.len(), 1, "{state}: no second line");
    }
}

/// A column turning private or public really changes what an agent sees, and writes
/// no row and sends no line: `settings.db` alone changes. What it brought into sight
/// is told by the assignee's next event, here its serve's own look.
#[tokio::test]
async fn a_real_column_flip_writes_nothing_and_sends_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    hylla_work::board_columns(&settings)
        .await
        .expect("seed columns");
    settings
        .vocab_column_declare("flip", 99)
        .await
        .expect("the column");
    let mut rules = given();
    rules.queue.eligible_columns.push("flip".to_owned());
    let declared = DeclaredColumns::new(["flip"]).expect("columns");
    let mut in_flip = Vec::new();
    for key in ["waiting-row", "started-row"] {
        let on = work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: orch(),
                    title: format!("Title of {key}"),
                    column: "flip".to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("card");
        in_flip.push(on);
    }
    let (on, running) = (&in_flip[0], &in_flip[1]);
    let row = assign(&work, on, Some("b-an1"), Some(2), Vec::new()).await;
    let other = assign(&work, running, Some("b-an2"), Some(1), Vec::new()).await;
    let started = work
        .assignment_report(
            "b-an2",
            &other.id,
            other.version,
            &active(),
            None,
            rules.rules(),
            &limits(),
        )
        .await
        .expect("started");

    let board = Board::new(&work, &settings);
    for private in [true, false] {
        let mark = work.high_water().await.expect("mark");
        board
            .change_column(
                &hylla_work::ColumnChange::Private {
                    name: "flip".to_owned(),
                    private,
                },
                &orch(),
            )
            .await
            .expect("flipped");
        let now_declared = hylla_work::board_columns(&settings).await.expect("columns");
        let sight = Sight::of(Reader::Agent, &now_declared);
        assert_eq!(
            sight.sees_place(hylla_work::Place::Card {
                column: Some("flip")
            }),
            !private,
            "control: the flip took"
        );
        assert_eq!(work.high_water().await.expect("mark"), mark, "{private}");
        assert_eq!(now(&work, on).await.version, row.version, "{private}");
        assert_eq!(
            now(&work, running).await.version,
            started.version,
            "{private}"
        );
        assert!(told_on(&work, on, "b-an1").await.is_empty(), "{private}");
        assert!(stop_lines(&work).await.is_empty(), "{private}");
    }

    let handed = work
        .queue_owed_check("b-an1", rules.rules())
        .await
        .expect("look")
        .expect("told at last");
    assert_eq!(handed.id, row.id);
    assert_eq!(told_on(&work, on, "b-an1").await.len(), 1);
}

/// Another writer putting started work back to wait stops it as surely as a hold, and
/// the session would go on working otherwise, so it hears the same line, once. Work not
/// begun and work changing hands have their own lines and none of this one.
#[tokio::test]
async fn an_orch_requeue_over_started_work_tells_its_holder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    let (_, started) = started_on(&work, "unoffered", "b-an1").await;
    rewrite(&work, &started, Some("b-an1"), waiting(), Vec::new())
        .await
        .expect("requeued");
    let said = stop_lines(&work).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    assert!(said[0].body.contains(&waiting()), "{}", said[0].body);
    assert!(
        said[0].body.contains(started.id.as_str()),
        "{}",
        said[0].body
    );

    let offered = card(&work, "offered").await;
    let told = assign_live(&work, &offered, "b-an2", 1).await;
    let running = start(&work, "b-an2", &told).await;
    let back = rewrite(&work, &running, Some("b-an2"), waiting(), Vec::new())
        .await
        .expect("requeued");
    let said = stop_lines(&work).await;
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().any(|l| l.to == ["b-an2"]), "{said:?}");
    assert_eq!(back.record.started_by, None, "it is no longer running");
    assert_eq!(
        lines(&work, &offered).await.len(),
        2,
        "its line and the stop"
    );

    let unbegun = card(&work, "unbegun").await;
    let told = assign_live(&work, &unbegun, "b-an3", 1).await;
    rewrite(&work, &told, Some("b-an3"), waiting(), Vec::new())
        .await
        .expect("edited");
    assert_eq!(stop_lines(&work).await.len(), 2, "not begun");

    let (_, passing) = started_on(&work, "passing", "r0").await;
    rewrite(&work, &passing, Some("r1"), waiting(), Vec::new())
        .await
        .expect("reassigned");
    assert_eq!(stop_lines(&work).await.len(), 2, "the other line says it");
}

/// A plain move of a session's own row's card, then the queue's release of it under that
/// session's name, is a stop that session made, so a stop line would only tell it what it
/// just did, under its old name too. Its next work still reaches it, and the stop is still
/// spent. A board move that speaks for the session finishes the row instead.
#[tokio::test]
async fn a_session_moving_its_own_card_gets_no_stop_line_for_that_row() {
    for by in ["b-an1", "old-name"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let (on, _) = started_on(&work, "doing", "b-an1").await;
        let later = card(&work, "later").await;
        let next = assign(&work, &later, Some("b-an1"), Some(5), Vec::new()).await;
        let moved = work
            .move_card(
                &on,
                Author::new("b-an1").expect("author"),
                "done",
                &columns(),
            )
            .await
            .expect("moved");

        let pushed = work
            .queue_released(&moved.id, by, given().rules())
            .await
            .expect("released");
        assert!(stop_lines(&work).await.is_empty(), "{by}");
        assert_eq!(pushed.len(), 1, "{by}: {pushed:?}");
        assert_eq!(pushed[0].id, next.id, "{by}");
        assert_eq!(now(&work, &on).await.record.started_by, None, "{by}");
    }
}

/// The silence is only for a session's own row on the card its own write released.
/// Another session's duty on that card still hears, and so does a session whose write
/// released some other card its running work waits on.
#[tokio::test]
async fn every_other_route_still_sends_a_stop_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let shared = card(&work, "shared").await;
    let first = assign(&work, &shared, Some("b-an1"), Some(1), Vec::new()).await;
    start(&work, "b-an1", &first).await;
    let second = work
        .assignment_set(
            AssignmentSet {
                duty: Some("second".to_owned()),
                ..set_of(&shared.id, Some("b-an2"), Some(1), waiting(), Vec::new())
            },
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("a second duty");
    start(&work, "b-an2", &second).await;
    let moved = work
        .move_card(
            &shared,
            Author::new("b-an1").expect("author"),
            "done",
            &columns(),
        )
        .await
        .expect("moved");
    work.queue_released(&moved.id, "b-an1", given().rules())
        .await
        .expect("released");
    let said = stop_lines(&work).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an2"], "{said:?}");

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gate = card_in(&work, "gate", "done").await;
    let doing = card(&work, "doing").await;
    let row = assign(&work, &doing, Some("b-an1"), Some(1), vec![gate.id.clone()]).await;
    start(&work, "b-an1", &row).await;
    let reopened = work
        .move_card(
            &gate,
            Author::new("b-an1").expect("author"),
            "backlog",
            &columns(),
        )
        .await
        .expect("moved");
    work.queue_released(&reopened.id, "b-an1", given().rules())
        .await
        .expect("released");
    let said = stop_lines(&work).await;
    assert_eq!(said.len(), 1, "another card's release: {said:?}");
    assert_eq!(said[0].to, ["b-an1"], "{said:?}");
}

/// A serve's look hands over a row with no offer once, saying truly what happened:
/// its own event, by the session, about no node. A second look writes nothing.
#[tokio::test]
async fn a_look_hands_over_what_is_owed_once_and_says_what_happened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;

    let handed = work
        .queue_owed_check("old-name", given().rules())
        .await
        .expect("look")
        .expect("handed over");
    assert_eq!(handed.id, row.id);
    let offer = handed.record.offer.expect("offered");
    assert_eq!(offer.cause, QueueTrigger::OwedCheck);
    assert_eq!(offer.by, "b-an1");
    let said = lines(&work, &on).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    assert_eq!(said[0].id, offer.line);
    let event = event_of(&work, &said[0]).await;
    assert_eq!(event.trigger, QueueTrigger::OwedCheck);
    assert_eq!(event.by, "b-an1");
    assert_eq!(event.source, None);

    let mark = work.high_water().await.expect("mark");
    let again = work
        .queue_owed_check("b-an1", given().rules())
        .await
        .expect("look");
    assert_eq!(again, None);
    assert_eq!(
        work.high_water().await.expect("mark"),
        mark,
        "no second line"
    );
}

/// Work put in a session's hands already running with no line says so, and a row a
/// newer line passed over is told again: the owed rule decides a look, as it does
/// every other event.
#[tokio::test]
async fn a_look_goes_by_the_owed_rule_for_running_and_passed_over_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let running = card(&work, "running").await;
    work.assignment_set(
        set_of(&running.id, Some("b-an2"), Some(1), active(), Vec::new()),
        None,
        quiet().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("set running");
    let handed = work
        .queue_owed_check("b-an2", given().rules())
        .await
        .expect("look")
        .expect("told");
    assert_eq!(
        handed.record.offer.expect("offered").cause,
        QueueTrigger::OwedCheck
    );
    let said = lines(&work, &running).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].body.contains("already started"), "{}", said[0].body);

    let (lesser, better) = an_agent_told_of_lesser_then_better(&work).await;
    let top = now(&work, &better).await;
    let top = work
        .assignment_report(
            "b-an1",
            &top.id,
            top.version,
            &active(),
            None,
            quiet().rules(),
            &limits(),
        )
        .await
        .expect("started");
    work.assignment_report(
        "b-an1",
        &top.id,
        top.version,
        &finished(),
        None,
        quiet().rules(),
        &limits(),
    )
    .await
    .expect("finished, under a queue declaring no event");
    assert_eq!(
        lines(&work, &lesser).await.len(),
        1,
        "control: not told yet"
    );
    let handed = work
        .queue_owed_check("b-an1", given().rules())
        .await
        .expect("look")
        .expect("told again");
    assert_eq!(handed.record.card, lesser.id);
    assert_eq!(lines(&work, &lesser).await.len(), 2);
}

/// Each way a look owes nothing: it writes nothing, and reads no head. What the rows
/// alone answer costs the rows alone. What needs a card or a blocker costs those, which
/// is far less than the board.
#[tokio::test]
async fn a_look_with_nothing_owed_writes_nothing_and_reads_no_head() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    for index in 0..40 {
        card(&work, &format!("pad-{index}")).await;
    }
    let told = card(&work, "told").await;
    assign_live(&work, &told, "b-an1", 1).await;
    started_on(&work, "started", "b-an2").await;
    let on_hold = card(&work, "on-hold").await;
    let row = assign(&work, &on_hold, Some("b-an3"), Some(1), Vec::new()).await;
    rewrite(&work, &row, Some("b-an3"), held(), Vec::new())
        .await
        .expect("held");
    let done = card(&work, "finished").await;
    let row = assign(&work, &done, Some("r0"), Some(1), Vec::new()).await;
    finish(&work, "r0", &row).await;
    let unranked = card(&work, "unranked").await;
    assign(&work, &unranked, Some("r3"), None, Vec::new()).await;
    let gate = card(&work, "gate").await;
    let blocked = card(&work, "blocked").await;
    assign(&work, &blocked, Some("r1"), Some(1), vec![gate.id.clone()]).await;
    let out = card_in(&work, "out", "backlog").await;
    assign(&work, &out, Some("r2"), Some(1), Vec::new()).await;

    let payload = || work.reader_payload_row_count().expect("the file's counter");
    let marks = || {
        work.reader_high_water_query_count()
            .expect("the file's counter")
    };
    let commits = || work.cas_commit_count().expect("the file's counter");
    let (rows_before, marks_before) = (payload(), marks());
    work.head().await.expect("head");
    let whole_board = payload() - rows_before;
    assert!(marks() > marks_before, "control: a head reads its mark");

    for (who, rows_alone) in [
        ("b-an1", true),
        ("b-an2", true),
        ("b-an3", true),
        ("r0", true),
        ("r3", true),
        ("r1", false),
        ("r2", false),
    ] {
        let (rows, read_marks, wrote) = (payload(), marks(), commits());
        let handed = work
            .queue_owed_check(who, given().rules())
            .await
            .expect("look");
        assert_eq!(handed, None, "{who}");
        assert_eq!(commits(), wrote, "{who}: wrote nothing");
        let cost = payload() - rows;
        assert!(cost < whole_board / 2, "{who}: {cost} of {whole_board}");
        if rows_alone {
            assert_eq!(marks(), read_marks, "{who}: the rows alone");
        }
    }
}

/// An undeclared event and the queue's own name get nothing, however owed. A card out
/// of sight gets no line, and with it back in sight the same look tells, the control.
#[tokio::test]
async fn a_look_sends_nothing_undeclared_or_out_of_reach() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;

    let mut undeclared = given();
    undeclared
        .queue
        .triggers
        .retain(|t| *t != QueueTrigger::OwedCheck);
    let mut renamed = given();
    renamed.queue.writes_as = "b-an1".to_owned();
    let hidden = hiding("ready");
    for (what, rules) in [
        ("undeclared", &undeclared),
        ("the queue's name", &renamed),
        ("out of sight", &hidden),
    ] {
        let handed = work
            .queue_owed_check("b-an1", rules.rules())
            .await
            .expect("no failure");
        assert_eq!(handed, None, "{what}");
        assert_eq!(now(&work, &on).await.version, row.version, "{what}");
        assert!(told_on(&work, &on, "b-an1").await.is_empty(), "{what}");
    }

    let person = Given {
        sight: Sight::person(),
        ..given()
    };
    let refused = work.queue_owed_check("b-an1", person.rules()).await;
    assert!(
        matches!(&refused, Err(WorkError::BadAssignment { .. })),
        "{refused:?}"
    );

    work.queue_owed_check("b-an1", given().rules())
        .await
        .expect("look")
        .expect("the control");
    assert_eq!(told_on(&work, &on, "b-an1").await.len(), 1);
}

/// A look at `who` under the shipped queue.
async fn look(work: &WorkGraph, who: &str) -> Option<Assignment> {
    work.queue_owed_check(who, given().rules())
        .await
        .expect("look")
}

/// `row` was told by a look, in one line on `on`, and another look adds nothing.
async fn told_by_a_look(work: &WorkGraph, who: &str, on: &WorkNode, row: &Assignment) {
    let handed = look(work, who)
        .await
        .expect("told once its blocker finished");
    assert_eq!(handed.id, row.id);
    assert_eq!(
        handed.record.offer.expect("offered").cause,
        QueueTrigger::OwedCheck
    );
    assert_eq!(lines(work, on).await.len(), 1);
    assert_eq!(look(work, who).await, None, "no second line");
    assert_eq!(lines(work, on).await.len(), 1);
}

/// A blocker card reaching a releasing column frees the row, and no one else tells it
/// when the move itself pushed nothing.
#[tokio::test]
async fn a_look_tells_a_row_whose_blocking_card_reached_a_released_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gate = card(&work, "gate").await;
    let on = card(&work, "held").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), vec![gate.id.clone()]).await;
    assert_eq!(
        look(&work, "b-an1").await,
        None,
        "control: the gate is open"
    );
    work.move_card(&gate, orch(), "done", &columns())
        .await
        .expect("moved");
    told_by_a_look(&work, "b-an1", &on, &row).await;
}

/// An answer frees the row a question held.
#[tokio::test]
async fn a_look_tells_a_row_whose_blocking_question_was_answered() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let asked_on = card(&work, "asked-on").await;
    let question = work
        .ask(
            &asked_on.id,
            NewQuestion {
                key: "which".to_owned(),
                author: orch(),
                title: "Which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("asked");
    let on = card(&work, "held").await;
    let row = assign(
        &work,
        &on,
        Some("b-an1"),
        Some(1),
        vec![question.id.clone()],
    )
    .await;
    assert_eq!(look(&work, "b-an1").await, None, "control: not answered");
    work.answer(&question, orch(), "this")
        .await
        .expect("answered");
    told_by_a_look(&work, "b-an1", &on, &row).await;
}

/// A finished duty frees the row it held, under a queue whose finish pushed nothing.
#[tokio::test]
async fn a_look_tells_a_row_whose_blocking_assignment_finished() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    let blocker = assign(&work, &first, Some("b-an2"), Some(1), Vec::new()).await;
    let on = card(&work, "held").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), vec![blocker.id.clone()]).await;
    assert_eq!(look(&work, "b-an1").await, None, "control: not finished");
    let quietly = async |row: &Assignment, state: String| {
        work.assignment_report(
            "b-an2",
            &row.id,
            row.version,
            &state,
            None,
            quiet().rules(),
            &limits(),
        )
        .await
        .expect("reported")
    };
    let started = quietly(&blocker, active()).await;
    quietly(&started, finished()).await;
    told_by_a_look(&work, "b-an1", &on, &row).await;
}

/// A step of a run holds its column in its body, so only its `step_of` edge says it
/// stands in a releasing column. A step still open holds its row, the control.
#[tokio::test]
async fn a_look_tells_a_row_whose_blocking_step_stands_in_a_released_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let step = async |key: &str, column: &str| {
        let run = work
            .create(
                hylla_work::NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: format!("run-{key}"),
                    author: orch(),
                    body: "wf".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("run");
        work.create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Card,
                key: format!("run-{key}:{key}"),
                author: orch(),
                body: column.to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("step")
    };
    let open_step = step("open-step", "running").await;
    let waits = card(&work, "waits").await;
    assign(
        &work,
        &waits,
        Some("b-an2"),
        Some(1),
        vec![open_step.id.clone()],
    )
    .await;
    assert_eq!(
        look(&work, "b-an2").await,
        None,
        "control: its step is open"
    );

    let done_step = step("done-step", "done").await;
    let on = card(&work, "held").await;
    let row = assign(
        &work,
        &on,
        Some("b-an1"),
        Some(1),
        vec![done_step.id.clone()],
    )
    .await;
    told_by_a_look(&work, "b-an1", &on, &row).await;
}

mod real_wait {
    use super::*;

    /// Two handovers racing freely from two handles land once, whichever order the
    /// scheduler gives: a loser is refused as drift, whole, with no second line; a pair
    /// read in turn lands one line too. The order where both read before either writes
    /// is forced in `a_handover_after_a_rival_landed_on_its_read_is_refused_whole`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_handovers_racing_land_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let rival = open(&dir).await;
        let (first, second) = (given(), given());
        for round in 0..5 {
            let who = format!("r{round}");
            let on = card(&work, &format!("race-{round}")).await;
            assign(&work, &on, Some(&who), Some(1), Vec::new()).await;
            let lock = HeldWriteLock::take(&dir.path().join("work.db"));
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                lock.release();
            };
            let (one, two, ()) = tokio::join!(
                work.queue_available(&who, first.rules()),
                rival.queue_available(&who, second.rules()),
                release,
            );
            let mut versions = Vec::new();
            let mut lost = 0;
            for result in [one, two] {
                match result {
                    Ok(NextWork::Next(row)) => versions.push(row.version),
                    Err(WorkError::Drift { .. }) => lost += 1,
                    other => panic!("round {round}: {other:?}"),
                }
            }
            assert_eq!(lines(&work, &on).await.len(), 1, "round {round}");
            match lost {
                1 => {}
                0 => assert_eq!(versions[0], versions[1], "round {round}: read in turn"),
                _ => panic!("round {round}: no one landed"),
            }
            assert_eq!(
                now(&work, &on)
                    .await
                    .record
                    .offer
                    .expect("offered")
                    .generation,
                now(&work, &on).await.version,
                "round {round}"
            );
        }
    }

    /// A rival's write on the next row, racing the report freely from another handle,
    /// never refuses the report, whichever order the scheduler gives: a rival landing
    /// first leaves the report's version standing, and a rival landing second is told
    /// its row is stale. The rival landing between the report's read and its landing is
    /// forced in `a_rival_on_the_next_row_after_a_reports_read_has_it_built_again`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_rival_on_the_next_row_does_not_refuse_the_report() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let rival = open(&dir).await;
        for round in 0..5 {
            let who = format!("r{round}");
            let doing = card(&work, &format!("doing-{round}")).await;
            let after = card(&work, &format!("after-{round}")).await;
            let row = assign(&work, &doing, Some(&who), Some(1), Vec::new()).await;
            let next_row = assign(&work, &after, Some(&who), Some(2), Vec::new()).await;
            let started = start(&work, &who, &row).await;
            let lock = HeldWriteLock::take(&dir.path().join("work.db"));
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                lock.release();
            };
            let (edited, reported, ()) = tokio::join!(
                rewrite(&rival, &next_row, Some(&who), waiting(), Vec::new()),
                report(&work, &who, &started, finished(), None),
                release,
            );
            let done = reported.expect("the report stands whichever landed first");
            assert_eq!(done.record.state, finished());
            if let Err(lost) = edited {
                assert!(
                    matches!(lost, AssignmentError::Stale { .. }),
                    "round {round}: {lost:?}"
                );
            }
            assert_eq!(lines(&work, &after).await.len(), 1, "round {round}");
        }
    }

    /// Two sessions under one name reporting a start from one version land once, in
    /// any round: the loser is told the row moved, so one run starts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_reports_racing_on_one_row_land_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let rival = open(&dir).await;
        for round in 0..5 {
            let who = format!("r{round}");
            let on = card(&work, &format!("raced-{round}")).await;
            let row = assign(&work, &on, Some(&who), Some(1), Vec::new()).await;
            let lock = HeldWriteLock::take(&dir.path().join("work.db"));
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                lock.release();
            };
            let (one, two, ()) = tokio::join!(
                report(&work, &who, &row, active(), None),
                report(&rival, &who, &row, active(), None),
                release,
            );
            let won = match (one, two) {
                (Ok(won), Err(WorkError::AssignmentDrift { current }))
                | (Err(WorkError::AssignmentDrift { current }), Ok(won)) => {
                    assert_eq!(
                        current,
                        Some(won.version.to_string()),
                        "round {round}: says what is there"
                    );
                    won
                }
                other => panic!("round {round}: exactly one lands: {other:?}"),
            };
            assert_eq!(now(&work, &on).await.version, won.version, "round {round}");
        }
    }

    /// Two serves looking at once for one session send one line and one offer. Both read
    /// before either can write, forced by a rival's lock. The loser's write is refused as
    /// drift, and it reads again and finds nothing owed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_looks_racing_send_one_line_and_one_offer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let rival = open(&dir).await;
        let (first, second) = (given(), given());
        for round in 0..5 {
            let who = format!("r{round}");
            let on = card(&work, &format!("race-{round}")).await;
            assign(&work, &on, Some(&who), Some(1), Vec::new()).await;
            let lock = HeldWriteLock::take(&dir.path().join("work.db"));
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                lock.release();
            };
            let (one, two, ()) = tokio::join!(
                work.queue_owed_check(&who, first.rules()),
                rival.queue_owed_check(&who, second.rules()),
                release,
            );
            let won = match (
                one.expect("a lost race reads again"),
                two.expect("a lost race reads again"),
            ) {
                (Some(won), None) | (None, Some(won)) => won,
                other => panic!("round {round}: exactly one tells: {other:?}"),
            };
            let said = lines(&work, &on).await;
            assert_eq!(said.len(), 1, "round {round}: {said:?}");
            let stands = now(&work, &on).await;
            assert_eq!(stands.version, won.version, "round {round}");
            assert_eq!(
                stands.record.offer.expect("offered").line,
                said[0].id,
                "round {round}"
            );
        }
    }

    /// A look racing an orch hold, both reading before either can write. Whichever lands
    /// first, a row that ends held carries no line. A look that lands first refuses the
    /// hold as stale, so the hold was never over a row the line spoke of.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_look_racing_a_hold_sends_no_line_on_the_held_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let rival = open(&dir).await;
        let rules = given();
        for round in 0..5 {
            let who = format!("r{round}");
            let on = card(&work, &format!("race-{round}")).await;
            let row = assign(&work, &on, Some(&who), Some(1), Vec::new()).await;
            let lock = HeldWriteLock::take(&dir.path().join("work.db"));
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                lock.release();
            };
            let (hold, looked, ()) = tokio::join!(
                rewrite(&rival, &row, Some(&who), held(), Vec::new()),
                work.queue_owed_check(&who, rules.rules()),
                release,
            );
            let looked = looked.expect("a lost race reads again");
            match hold {
                Ok(written) => {
                    assert_eq!(looked, None, "round {round}");
                    assert_eq!(written.record.state, held(), "round {round}");
                    assert_eq!(now(&work, &on).await.record.offer, None, "round {round}");
                    assert!(lines(&work, &on).await.is_empty(), "round {round}");
                }
                Err(AssignmentError::Stale { .. }) => {
                    let told = looked.expect("the look landed first");
                    assert_eq!(told.id, row.id, "round {round}");
                    assert_eq!(lines(&work, &on).await.len(), 1, "round {round}");
                }
                Err(other) => panic!("round {round}: {other:?}"),
            }
        }
    }
}

/// A session that began a row holds its key already. Hiding the row when its card goes out
/// of sight would leave it no word to stop and no way to say it finished. A row only
/// waiting there is the control: the same steps leave its assignee nothing.
#[tokio::test]
async fn a_row_begun_stays_with_its_assignee_when_its_card_goes_out_of_sight() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    // A row starts only where work is handed out, so its card stood in sight then.
    let column = given().queue.eligible_columns[0].clone();
    let begun_on = card_in(&work, "begun-key", &column).await;
    let row = assign(&work, &begun_on, Some("b-an1"), Some(1), Vec::new()).await;
    let started = start(&work, "b-an1", &row).await;
    let unbegun_on = card_in(&work, "unbegun-key", &column).await;
    let unbegun = assign(&work, &unbegun_on, Some("b-an2"), Some(1), Vec::new()).await;
    work.delete_card(&begun_on).await.expect("deleted");
    work.delete_card(&unbegun_on).await.expect("deleted");
    let hidden = hiding(&column);

    let control = work
        .queue_next("b-an2", hidden.rules())
        .await
        .expect("next");
    assert!(
        matches!(&control, NextWork::Waiting(rows) if rows.is_empty()),
        "control: a row not begun leaves: {control:?}"
    );
    let refused = work
        .assignment_report(
            "b-an2",
            &unbegun.id,
            unbegun.version,
            &active(),
            None,
            hidden.rules(),
            &limits(),
        )
        .await
        .expect_err("control: a report on a row not begun is refused");
    assert!(
        matches!(&refused, WorkError::BadAssignment { reason }
            if reason.contains("holds no such assignment")),
        "{refused:?}"
    );

    let read = work
        .queue_next("b-an1", hidden.rules())
        .await
        .expect("next");
    let current = match read {
        NextWork::Waiting(rows) if rows.len() == 1 && rows[0].0.id == started.id => {
            rows[0].0.clone()
        }
        other => panic!("the row stays: {other:?}"),
    };
    let done = work
        .assignment_report(
            "b-an1",
            &current.id,
            current.version,
            &finished(),
            None,
            hidden.rules(),
            &limits(),
        )
        .await
        .expect("it can say it finished");
    assert_eq!(done.record.state, finished());
}

/// A row on a card deleted from a column the reader may not see is nothing to its own
/// assignee: no read returns it and a report on it reads as a report on no row, whatever
/// version it names. A row deleted in sight stays, and the same row reads under a sight
/// that takes in that column, the controls.
#[tokio::test]
async fn a_row_on_a_card_deleted_out_of_sight_is_nothing_to_its_assignee() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let secret = card_in(&work, "secret-key", "secret").await;
    let hidden_row = assign(&work, &secret, Some("b-an1"), Some(1), Vec::new()).await;
    let public = card_in(&work, "public-key", "backlog").await;
    let shown_row = assign(&work, &public, Some("b-an1"), Some(2), Vec::new()).await;
    work.delete_card(&secret).await.expect("deleted");
    work.delete_card(&public).await.expect("deleted");
    let lines_before = work
        .head()
        .await
        .expect("head")
        .ids_of(WorkNodeKind::Comment);

    let hidden = hiding("secret");
    let only_shown = |next: &NextWork| match next {
        NextWork::Waiting(rows) => {
            rows.len() == 1
                && rows[0].0.id == shown_row.id
                && matches!(rows[0].1, QueueWait::CardGone)
        }
        _ => false,
    };
    let read = work
        .queue_next("b-an1", hidden.rules())
        .await
        .expect("next");
    assert!(only_shown(&read), "{read:?}");
    let free = work
        .queue_available("b-an1", hidden.rules())
        .await
        .expect("available");
    assert!(only_shown(&free), "{free:?}");
    let seen = work
        .queue_next("b-an1", given().rules())
        .await
        .expect("next");
    assert!(
        matches!(&seen, NextWork::Waiting(rows) if rows.len() == 2),
        "control: in sight: {seen:?}"
    );

    let word = async |id: &NodeId, version: uuid::Uuid| {
        work.assignment_report(
            "b-an1",
            id,
            version,
            &active(),
            None,
            hidden.rules(),
            &limits(),
        )
        .await
        .expect_err("refused")
        .to_string()
    };
    let nothing = word(
        &work
            .id_for(WorkNodeKind::Assignment, "no-such-row")
            .expect("an id"),
        hidden_row.version,
    )
    .await;
    assert_eq!(word(&hidden_row.id, hidden_row.version).await, nothing);
    assert_eq!(
        word(&hidden_row.id, uuid::Uuid::new_v4()).await,
        nothing,
        "a version cannot probe it"
    );
    assert_ne!(
        word(&shown_row.id, shown_row.version).await,
        nothing,
        "control: a row it holds says why it cannot start"
    );
    assert_eq!(
        work.head()
            .await
            .expect("head")
            .ids_of(WorkNodeKind::Comment),
        lines_before,
        "no line went"
    );
}

/// What only the queue's holder may do to a row that cannot be read, on a real file. A
/// new version finishes it, carrying only what its id says. Its old bytes stay closed,
/// the row reads from then on, and what waited on it is told by the release.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn a_bad_row_is_finished_by_its_holder_and_keeps_its_old_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "bad-on").await;
    let duty = "a.b/c";
    let bad = work
        .assignment_set(
            AssignmentSet {
                duty: Some(duty.to_owned()),
                ..set_of(&on.id, Some("b-an1"), Some(1), waiting(), Vec::new())
            },
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("written");
    let other = card(&work, "other").await;
    let good = assign(&work, &other, Some("b-an2"), Some(1), Vec::new()).await;
    let waits_on = card(&work, "waits-on").await;
    assign(
        &work,
        &waits_on,
        Some("b-an3"),
        Some(1),
        vec![bad.id.clone()],
    )
    .await;
    store_content(&dir, bad.id.as_str(), MISSING_ITS_TIME);
    let rules = given();
    let done = finished();

    let refused = |outcome: Result<Option<Assignment>, WorkError>, what: &str| {
        assert!(
            matches!(outcome, Err(WorkError::BadAssignment { .. })),
            "{what}: {outcome:?}"
        );
    };
    refused(
        work.repair_bad_row(&bad.id, &waiting(), orch(), rules.rules())
            .await,
        "a state that does not finish",
    );
    refused(
        work.repair_bad_row(
            &bad.id,
            &done,
            Author::new("b-an2").expect("author"),
            rules.rules(),
        )
        .await,
        "another writer",
    );
    let person = Given {
        sight: Sight::person(),
        ..given()
    };
    refused(
        work.repair_bad_row(&bad.id, &done, orch(), person.rules())
            .await,
        "a person's sight",
    );
    let nothing = work
        .id_for(WorkNodeKind::Assignment, "no-such-row")
        .expect("an id");
    for (what, id) in [
        ("a row that reads", &good.id),
        ("no row", &nothing),
        ("a card", &on.id),
    ] {
        assert_eq!(
            work.repair_bad_row(id, &done, orch(), rules.rules())
                .await
                .expect("one answer"),
            None,
            "{what}"
        );
    }
    names_row(
        &work
            .queue_next("b-an2", rules.rules())
            .await
            .expect_err("control: the row still stops the queue"),
        &bad,
    );

    let plain = rusqlite::Connection::open(dir.path().join("work.db")).expect("plain connection");
    let open_bytes = |plain: &rusqlite::Connection| -> String {
        plain
            .query_row(
                &format!(
                    "SELECT content FROM nodes WHERE node_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [bad.id.as_str()],
                |row| row.get(0),
            )
            .expect("the open row")
    };
    let bytes = open_bytes(&plain);
    let repaired = work
        .repair_bad_row(&bad.id, &done, orch(), rules.rules())
        .await
        .expect("the repair")
        .expect("the row");
    assert_eq!(repaired.id, bad.id);
    assert_eq!(repaired.record.card, on.id);
    assert_eq!(repaired.record.duty.as_deref(), Some(duty));
    assert_eq!(repaired.record.state, done);
    for empty in [
        &repaired.record.owner,
        &repaired.record.assignee,
        &repaired.record.note,
        &repaired.record.held_by,
        &repaired.record.started_by,
    ] {
        assert_eq!(empty, &None, "{repaired:?}");
    }
    assert_eq!(repaired.record.rank, None);
    assert_eq!(repaired.record.offer, None);
    assert!(repaired.record.blocked_by.is_empty());
    assert_eq!(repaired.scope, "");
    assert_eq!(repaired.author.as_str(), "orch");
    assert_ne!(open_bytes(&plain), bytes, "a new version stands");
    let at_bad_write: serde_json::Value = serde_json::from_str(&bytes).expect("still JSON");
    assert!(
        at_bad_write["assignment"].get("at").is_none(),
        "control: these are the bytes that could not be read: {bytes}"
    );
    let mut closed_read = plain
        .prepare(&format!(
            "SELECT content FROM nodes WHERE node_id = ?1 AND {closed}",
            closed = closed_sql("")
        ))
        .expect("the read");
    let closed: Vec<String> = closed_read
        .query_map([bad.id.as_str()], |row| row.get(0))
        .expect("the history")
        .collect::<Result<_, _>>()
        .expect("each version");
    assert_eq!(closed, [bytes], "the old bytes stay, closed");

    let read = work
        .assignment(&on.id, Some(duty))
        .await
        .expect("it reads")
        .expect("there");
    assert_eq!(read, repaired);
    assert_eq!(
        work.repair_bad_row(&bad.id, &done, orch(), rules.rules())
            .await
            .expect("one answer"),
        None,
        "it reads now"
    );
    assert_eq!(next_id(&next_of(&work, "b-an2").await), &good.id);

    assert_eq!(now(&work, &waits_on).await.record.offer, None, "not yet");
    let told = work
        .queue_released(&repaired.id, "orch", rules.rules())
        .await
        .expect("released");
    assert_eq!(told.len(), 1, "{told:?}");
    let offer = now(&work, &waits_on).await.record.offer.expect("told");
    assert_eq!(offer.cause, QueueTrigger::Released);
    assert_eq!(lines(&work, &waits_on).await.len(), 1);

    let again = work
        .assignment_set(
            AssignmentSet {
                duty: Some(duty.to_owned()),
                ..set_of(&on.id, Some("b-an1"), Some(1), waiting(), Vec::new())
            },
            Some(read.version),
            given().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("an ordinary row from then on");
    assert_eq!(again.record.assignee.as_deref(), Some("b-an1"));
}

/// One bad row stops no look: the session gets its work, and the look says which row
/// it went without, so the serve can say so loudly.
#[tokio::test]
async fn a_bad_row_stops_no_look_and_the_look_names_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "work").await;
    assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let bad_on = card(&work, "bad-on").await;
    let bad = assign(&work, &bad_on, Some("b-an2"), Some(1), Vec::new()).await;
    store_content(&dir, bad.id.as_str(), MISSING_ITS_TIME);

    let failed = work
        .queue_owed_check("b-an1", given().rules())
        .await
        .expect_err("it names the row it went without");
    names_row(&failed, &bad);
    assert!(now(&work, &on).await.record.offer.is_some());
    assert_eq!(lines(&work, &on).await.len(), 1);
}

/// Every open edge row stored from or to `id`, as (from, to, kind, opened at), read
/// from the file itself: a graph read leaves out an edge whose other end is closed.
fn open_edge_rows(dir: &tempfile::TempDir, id: &NodeId) -> Vec<(String, String, String, i64)> {
    let plain = rusqlite::Connection::open(dir.path().join("work.db")).expect("plain connection");
    let mut read = plain
        .prepare(&format!(
            "SELECT from_id, to_id, relation_kind, snapshot_start FROM edges
             WHERE {open} AND (from_id = ?1 OR to_id = ?1)
             ORDER BY from_id, to_id, relation_kind",
            open = open_sql("")
        ))
        .expect("query");
    read.query_map([id.as_str()], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .expect("rows")
    .collect::<Result<_, _>>()
    .expect("rows")
}

/// A report on a duty, under a queue that hands nothing over, adds no thread line,
/// moves no card and makes no card version. The edge the duty's first write opened
/// to its card is the same row, still open, over the revised duty.
#[tokio::test]
async fn a_report_leaves_the_card_as_it_was_and_the_duty_edge_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "reported").await;
    card(&work, "other").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let edge = open_edge_rows(&dir, &row.id);
    assert_eq!(edge.len(), 1, "control: {edge:?}");
    assert_eq!(
        (edge[0].0.as_str(), edge[0].1.as_str(), edge[0].2.as_str()),
        (row.id.as_str(), on.id.as_str(), "duty_of"),
        "control"
    );
    let order = hylla_work::board_order(&work).await.expect("order");
    let head = work.head().await.expect("head");
    let latest = head.thread_latest(&on.id).expect("latest");
    let touched = head.card_touched(&on.id).expect("touched");

    let started = work
        .assignment_report(
            "b-an1",
            &row.id,
            row.version,
            &active(),
            None,
            quiet().rules(),
            &limits(),
        )
        .await
        .expect("started");
    assert_ne!(
        started.version, row.version,
        "control: the duty's row was revised"
    );

    assert_eq!(
        hylla_work::board_order(&work).await.expect("order"),
        order,
        "no card moved"
    );
    let head = work.head().await.expect("head");
    assert_eq!(head.thread_latest(&on.id).expect("latest"), latest);
    assert_eq!(head.card_touched(&on.id).expect("touched"), touched);
    assert_eq!(
        head.node(&on.id).expect("card").uuid,
        on.uuid,
        "no new card version"
    );
    assert!(
        head.sources_into(&on.id, WorkEdgeKind::On).is_empty(),
        "no thread line"
    );
    assert_eq!(
        open_edge_rows(&dir, &row.id),
        edge,
        "the same edge row, still open"
    );
    assert_eq!(
        head.sources_into(&on.id, WorkEdgeKind::DutyOf),
        std::slice::from_ref(&row.id)
    );
}

/// A text edit of the card, made over the card version read before a duty's state
/// report, still lands: the report made no card version for it to drift on.
#[tokio::test]
async fn a_card_edit_over_the_version_read_before_a_report_lands() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "edited").await;
    let row = assign(&work, &on, Some("b-an1"), Some(1), Vec::new()).await;
    let read = work.node(&on.id).await.expect("the card as read");

    work.assignment_report(
        "b-an1",
        &row.id,
        row.version,
        &active(),
        None,
        quiet().rules(),
        &limits(),
    )
    .await
    .expect("started");

    let edited = work
        .revise(&read, orch(), "new words")
        .await
        .expect("the edit lands");
    assert_eq!(edited.body, "new words");
}

/// A first write that lands beside a revision of another row, here the stale offer
/// it spends, carries the duty's edge to its card in that same write.
#[tokio::test]
async fn a_first_write_beside_another_rows_revision_carries_its_edge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let parked = card(&work, "parked").await;
    let told = assign_live(&work, &parked, "b-an1", 1).await;
    assert!(told.record.offer.is_some(), "control: told");
    work.move_card(&parked, orch(), "backlog", &columns())
        .await
        .expect("moved with nothing told");
    let fresh = card(&work, "fresh").await;
    assert!(
        now(&work, &parked).await.record.offer.is_some(),
        "control: the move left the offer for the next write to spend"
    );

    let row = assign(&work, &fresh, Some("b-an2"), Some(1), Vec::new()).await;

    assert_eq!(
        now(&work, &parked).await.record.offer,
        None,
        "control: the same write revised the parked row"
    );
    let edge = open_edge_rows(&dir, &row.id);
    assert_eq!(edge.len(), 1, "{edge:?}");
    assert_eq!(
        (edge[0].0.as_str(), edge[0].1.as_str(), edge[0].2.as_str()),
        (row.id.as_str(), fresh.id.as_str(), "duty_of")
    );
}

/// The board's delete of a card with two duties closes both duties' edges in its
/// one write and counts them, then ends both duties as before.
#[tokio::test]
async fn the_board_delete_closes_each_duty_edge_and_ends_each_duty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = seeded_settings(&dir).await;
    let on = card(&work, "two-duties").await;
    let duty = |act: &str| AssignmentSet {
        duty: Some(act.to_owned()),
        ..set_of(&on.id, Some("b-an1"), Some(1), waiting(), Vec::new())
    };
    let mut ids = Vec::new();
    for act in ["ship", "publish"] {
        let row = work
            .assignment_set(duty(act), None, quiet().rules(), &known(), &limits())
            .await
            .expect("written");
        ids.push(row.id);
    }
    ids.sort();
    assert_eq!(
        open_edge_rows(&dir, &on.id).len(),
        2,
        "control: one edge per duty"
    );

    let done = Board::new(&work, &settings)
        .delete_card(&on)
        .await
        .expect("deleted");

    assert_eq!(done.queue_push_failed, None);
    assert_eq!(done.deleted.edges_closed, 2, "both duties' edges");
    let mut ended = done.deleted.duties_ended.clone();
    ended.sort();
    assert_eq!(ended, ids, "both duties end");
    assert!(
        open_edge_rows(&dir, &on.id).is_empty(),
        "no open edge names the card"
    );
    for act in ["ship", "publish"] {
        let row = work
            .assignment(&on.id, Some(act))
            .await
            .expect("read")
            .expect("kept");
        assert_eq!(row.record.state, finished(), "{act}");
    }
}

/// A board on real files with the shipped queue declared, as a serve's moves run on it.
async fn seeded(dir: &tempfile::TempDir) -> (WorkGraph, SettingsDb) {
    let work = open(dir).await;
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    hylla_work::board_columns(&settings).await.expect("columns");
    settings.seed_default_board_queue().await.expect("seeded");
    settings
        .seed_default_board_settled()
        .await
        .expect("settled seeded");
    (work, settings)
}

/// R1 on card A, b-an1's and started; R2 on card B, b-an2's, ranked and waiting on
/// R1, with B in a column work is handed out of.
struct Chain {
    a: WorkNode,
    b: WorkNode,
    r1: Assignment,
    r2: Assignment,
}

async fn chain(work: &WorkGraph) -> Chain {
    let (a, r1) = started_on(work, "a", "b-an1").await;
    let b = card(work, "b").await;
    let r2 = assign(work, &b, Some("b-an2"), Some(1), vec![r1.id.clone()]).await;
    Chain { a, b, r1, r2 }
}

fn named(name: &str) -> Author {
    Author::new(name).expect("author")
}

/// `id`'s row as it stands now, with who wrote it.
async fn row_now(work: &WorkGraph, id: &NodeId) -> WorkNode {
    work.node(id).await.expect("the row reads")
}

fn means_of(row: &WorkNode) -> QueueStateMeans {
    let state = &row.assignment.as_ref().expect("a row").state;
    given().queue.state(state).expect("declared").means
}

/// The assignee's own move of its card to Done finishes its row in the move's own
/// write and frees what waited on it, with no stop line for the finisher.
/// Red: `land_move` lands the move with empty queue parts.
#[tokio::test]
async fn the_assignees_move_to_done_finishes_its_row_in_the_same_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, b, r1, r2 } = chain(&work).await;
    let board = Board::new(&work, &settings);
    let me = named("b-an1");

    let moved = board
        .place_outcome_speaking(&a, &me, Some(&me), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.card.column.as_deref(), Some("done"));
    assert_eq!(moved.finished, vec![r1.id.clone()]);
    let row = row_now(&work, &r1.id).await;
    assert_eq!(means_of(&row), QueueStateMeans::Finished, "{row:?}");
    assert_eq!(row.author.as_str(), "b-an1");
    let head = work.head().await.expect("head");
    let start = |id: &NodeId| head.version(id).expect("version").window.snapshot_start;
    assert_eq!(start(&a.id), start(&r1.id), "one write");
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an2"]);
    assert_eq!(
        event_of(&work, &said[0]).await.trigger,
        QueueTrigger::Released
    );
    assert!(
        stop_lines(&work)
            .await
            .iter()
            .all(|line| line.to != ["b-an1"]),
        "no stop line for the finisher"
    );
    assert!(
        matches!(next_of(&work, "b-an2").await, NextWork::Next(row) if row.id == r2.id),
        "R2 is next"
    );
}

/// A move by someone else stops the row as before, and what waits on the row is freed
/// all the same, since its card is in a releasing column.
/// Red: in `released`, count a duty as released only in a finished state.
#[tokio::test]
async fn a_move_by_another_stops_the_row_and_frees_what_waits_on_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, b, r1, r2 } = chain(&work).await;
    let board = Board::new(&work, &settings);

    let moved = board
        .place_outcome_speaking(&a, &orch(), Some(&orch()), "done", None)
        .await
        .expect("moved");
    assert!(moved.finished.is_empty());
    let row = row_now(&work, &r1.id).await;
    assert_eq!(means_of(&row), QueueStateMeans::Active, "{row:?}");
    assert_eq!(row.assignment.as_ref().expect("row").started_by, None);
    assert_ne!(row.author.as_str(), "orch");
    let stops = stop_lines(&work).await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].to, ["b-an1"]);
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an2"]);
    assert_eq!(
        event_of(&work, &said[0]).await.trigger,
        QueueTrigger::Released
    );
    assert!(
        matches!(next_of(&work, "b-an2").await, NextWork::Next(row) if row.id == r2.id),
        "R2 is next"
    );
}

/// A serve that has unfinished work on the card cannot move it as someone else.
/// Red: in `finish_on_move`, go on with today's move when `by` is not `speaks_for`.
#[tokio::test]
async fn a_move_written_as_another_name_is_refused_when_the_serve_has_work_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, r1, .. } = chain(&work).await;
    let board = Board::new(&work, &settings);
    let before = work.node(&a.id).await.expect("card").uuid;

    let refused = board
        .place_outcome_speaking(&a, &named("b-an3"), Some(&named("b-an1")), "done", None)
        .await
        .expect_err("refused");
    assert!(
        refused.to_string().contains(
            "author b-an3 is not this serve's name b-an1, which has unfinished work on this \
             card; move it as b-an1"
        ),
        "{refused}"
    );
    assert_eq!(work.node(&a.id).await.expect("card").uuid, before);
    assert_eq!(
        means_of(&row_now(&work, &r1.id).await),
        QueueStateMeans::Active
    );
}

/// A move that speaks for no one, as the person's or the command line's, finishes
/// nothing: the row stops as before.
/// Red: in `land_move`, take `by` as `speaks_for` when none is given.
#[tokio::test]
async fn a_move_speaking_for_no_one_finishes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, r1, .. } = chain(&work).await;
    let board = Board::new(&work, &settings);

    let moved = board
        .place_outcome_speaking(&a, &named("b-an1"), None, "done", None)
        .await
        .expect("moved");
    assert!(moved.finished.is_empty());
    let row = row_now(&work, &r1.id).await;
    assert_eq!(means_of(&row), QueueStateMeans::Active, "{row:?}");
    assert_eq!(row.assignment.as_ref().expect("row").started_by, None);
}

/// The move refuses whole, and writes nothing, when its mover's row there cannot
/// finish, saying which row, why, and what to do.
async fn refused_whole(work: &WorkGraph, settings: &SettingsDb, a: &WorkNode) -> String {
    let board = Board::new(work, settings);
    let me = named("b-an1");
    let mark = work.high_water().await.expect("mark");
    let before = work.node(&a.id).await.expect("card").uuid;
    let refused = board
        .place_outcome_speaking(a, &me, Some(&me), "done", None)
        .await
        .expect_err("refused");
    assert_eq!(work.node(&a.id).await.expect("card").uuid, before);
    assert_eq!(
        work.high_water().await.expect("mark"),
        mark,
        "nothing written"
    );
    refused.to_string()
}

/// Red: in `finish_on_move`, skip `may_report` for each row.
#[tokio::test]
async fn a_move_refuses_whole_when_its_row_was_never_started() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let a = card(&work, "a").await;
    let r1 = assign(&work, &a, Some("b-an1"), Some(1), Vec::new()).await;

    let said = refused_whole(&work, &settings, &a).await;
    assert!(
        said.contains(&format!(
            "assignment {} on this card cannot finish: it was never started. Report it \
             started with hylla_assignment_report, then move the card again.",
            r1.id
        )),
        "{said}"
    );
}

/// Red: in `may_report`, let a started row finish without asking `open_blockers`.
#[tokio::test]
async fn a_move_refuses_whole_when_its_row_still_waits_on_a_blocker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let gate = card_in(&work, "gate", "done").await;
    let a = card(&work, "a").await;
    let row = assign(&work, &a, Some("b-an1"), Some(1), vec![gate.id.clone()]).await;
    let r1 = start(&work, "b-an1", &row).await;
    work.move_card(&gate, orch(), "backlog", &columns())
        .await
        .expect("the gate moved back");

    let said = refused_whole(&work, &settings, &a).await;
    assert!(
        said.contains(&format!(
            "assignment {} on this card cannot finish: it still waits on 1 open thing",
            r1.id
        )),
        "{said}"
    );
    assert_eq!(
        means_of(&row_now(&work, &r1.id).await),
        QueueStateMeans::Active
    );
}

/// Red: in `cannot_finish`, drop the arm for a held row.
#[tokio::test]
async fn a_move_refuses_whole_when_its_row_is_held_by_another() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let (a, started) = started_on(&work, "a", "b-an1").await;
    let hold = rewrite(&work, &started, Some("b-an1"), held(), Vec::new())
        .await
        .expect("held by orch");
    assert_eq!(hold.record.held_by.as_deref(), Some("orch"), "control");

    let said = refused_whole(&work, &settings, &a).await;
    assert!(
        said.contains(&format!(
            "assignment {} on this card cannot finish: it is on hold by orch, and only orch \
             can lift the hold.",
            hold.id
        )),
        "{said}"
    );
}

/// Two started duties of the mover on one card finish in one write, and each row they
/// held is freed under its own finish.
/// Red: in `finish_on_move`, run `follow_report` for the first row only.
#[tokio::test]
async fn a_move_finishes_every_started_duty_of_its_mover_on_the_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let (a, first) = started_on(&work, "a", "b-an1").await;
    let second = work
        .assignment_set(
            AssignmentSet {
                duty: Some("second".to_owned()),
                ..set_of(&a.id, Some("b-an1"), Some(2), waiting(), Vec::new())
            },
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("a second duty");
    let second = start(&work, "b-an1", &second).await;
    let b = card(&work, "b").await;
    let c = card(&work, "c").await;
    assign(&work, &b, Some("b-an2"), Some(1), vec![first.id.clone()]).await;
    assign(&work, &c, Some("b-an3"), Some(1), vec![second.id.clone()]).await;
    let board = Board::new(&work, &settings);
    let me = named("b-an1");

    let moved = board
        .place_outcome_speaking(&a, &me, Some(&me), "done", None)
        .await
        .expect("moved");
    let mut both = vec![first.id.clone(), second.id.clone()];
    both.sort();
    assert_eq!(moved.finished, both);
    let head = work.head().await.expect("head");
    let start_of = |id: &NodeId| head.version(id).expect("version").window.snapshot_start;
    assert_eq!(start_of(&first.id), start_of(&second.id), "one write");
    for (on, to, freed_by) in [(&b, "b-an2", &first), (&c, "b-an3", &second)] {
        let said = lines(&work, on).await;
        assert_eq!(said.len(), 1, "{to}: {said:?}");
        assert_eq!(said[0].to, [to]);
        let event = event_of(&work, &said[0]).await;
        assert_eq!(event.trigger, QueueTrigger::Released);
        assert_eq!(event.source.expect("source").node, freed_by.id, "{to}");
    }
}

/// Another session's started duty on the same card stops, and only that session hears
/// a stop line.
/// Red: in `finish_on_move`, finish every unfinished row on the card.
#[tokio::test]
async fn a_move_finishes_only_its_movers_rows_and_stops_the_others() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let (a, r1) = started_on(&work, "a", "b-an1").await;
    let other = work
        .assignment_set(
            AssignmentSet {
                duty: Some("other".to_owned()),
                ..set_of(&a.id, Some("b-an2"), Some(1), waiting(), Vec::new())
            },
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("another duty");
    let other = start(&work, "b-an2", &other).await;
    let board = Board::new(&work, &settings);
    let me = named("b-an1");

    let moved = board
        .place_outcome_speaking(&a, &me, Some(&me), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.finished, vec![r1.id.clone()]);
    let theirs = row_now(&work, &other.id).await;
    assert_eq!(means_of(&theirs), QueueStateMeans::Active, "{theirs:?}");
    assert_eq!(theirs.assignment.as_ref().expect("row").started_by, None);
    let stops = stop_lines(&work).await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].to, ["b-an2"]);
}

/// A move to a column that releases nothing finishes nothing, even by the assignee.
/// Red: in `land_move`, finish on a move into any column.
#[tokio::test]
async fn the_assignees_move_out_of_the_handed_out_columns_finishes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, r1, .. } = chain(&work).await;
    let board = Board::new(&work, &settings);
    let me = named("b-an1");

    let moved = board
        .place_outcome_speaking(&a, &me, Some(&me), "backlog", None)
        .await
        .expect("moved");
    assert!(moved.finished.is_empty());
    let row = row_now(&work, &r1.id).await;
    assert_eq!(means_of(&row), QueueStateMeans::Active, "{row:?}");
    assert_eq!(row.assignment.as_ref().expect("row").started_by, None);
}

/// A row on the board that cannot be read refuses the assignee's move, as it refuses
/// the assignee's report, and nothing lands.
/// Red: in `finish_on_move`, build the write with `QueueWrite::of_readable_rows`.
#[tokio::test]
async fn a_row_that_cannot_be_read_refuses_the_assignees_move_as_its_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, r1, .. } = chain(&work).await;
    let elsewhere = card(&work, "elsewhere").await;
    let bad = assign(&work, &elsewhere, Some("b-an4"), Some(1), Vec::new()).await;
    store_content(&dir, bad.id.as_str(), UNREADABLE);

    let reported = report(&work, "b-an1", &r1, finished(), None)
        .await
        .expect_err("the report refuses");
    let said = refused_whole(&work, &settings, &a).await;
    assert_eq!(said, reported.to_string());
    assert_eq!(
        means_of(&row_now(&work, &r1.id).await),
        QueueStateMeans::Active
    );
}

/// A line handing over work says the move to Done finishes it, and when the report is
/// still the act: a started row's line asks no start.
/// Red: restore the line's old words, which name only the report.
#[tokio::test]
async fn a_handover_line_names_the_move_to_done_and_the_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let fresh = card(&work, "fresh").await;
    assign_live(&work, &fresh, "b-an1", 1).await;
    let running = card(&work, "running").await;
    work.assignment_set(
        set_of(&running.id, Some("b-an2"), Some(1), active(), Vec::new()),
        None,
        given().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("set running");
    let done_words = "When it is done, move its card to Done with hylla_card_move: that \
                      finishes it. Report it finished instead on a standing card or one others \
                      still work on.";

    let said = lines(&work, &fresh).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let body = &said[0].body;
    assert!(body.starts_with("Next work for b-an1"), "{body}");
    assert!(
        body.contains("then hylla_assignment_report with the state"),
        "{body}"
    );
    assert!(body.contains(done_words), "{body}");

    let said = lines(&work, &running).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let body = &said[0].body;
    assert!(
        body.starts_with("Work already started, now for b-an2"),
        "{body}"
    );
    assert!(!body.contains("when you start"), "{body}");
    assert!(body.contains(done_words), "{body}");
}

/// The person's move of a card to Done frees what waited on the duties there, and
/// stops those duties: the person finishes no one's work.
/// Red: in `released`, count a duty as released only in a finished state.
#[tokio::test]
async fn the_persons_move_to_done_frees_what_waited_and_stops_the_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, b, r1, r2 } = chain(&work).await;
    let board = Board::new(&work, &settings);
    let person = Author::new(hylla_work::DEVELOPER).expect("the person");

    board
        .place_outcome_speaking(&a, &person, None, "done", None)
        .await
        .expect("moved");
    let row = row_now(&work, &r1.id).await;
    assert_eq!(means_of(&row), QueueStateMeans::Active, "{row:?}");
    assert_eq!(row.assignment.as_ref().expect("row").started_by, None);
    let stops = stop_lines(&work).await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].to, ["b-an1"]);
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an2"]);
    assert!(
        matches!(next_of(&work, "b-an2").await, NextWork::Next(row) if row.id == r2.id),
        "R2 is next"
    );
}

/// A duty's release follows its card's column: the card moved back out of Done, its
/// duty still unfinished, holds what waits on it again.
/// Red: in `released`, count a duty as released only in a finished state, and the
/// control below fails.
#[tokio::test]
async fn a_card_moved_back_out_of_done_holds_what_waits_on_its_duty_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, r2, .. } = chain(&work).await;
    let board = Board::new(&work, &settings);

    let moved = board
        .place_outcome(&a, &orch(), "done", None)
        .await
        .expect("moved");
    assert!(
        matches!(next_of(&work, "b-an2").await, NextWork::Next(row) if row.id == r2.id),
        "control: R2 is free while A is in Done"
    );
    let column = given().queue.eligible_columns[0].clone();
    board
        .place_outcome(&moved.card, &orch(), &column, None)
        .await
        .expect("moved back");
    assert!(
        matches!(
            next_of(&work, "b-an2").await,
            NextWork::Waiting(rows) if matches!(&rows[0].1, QueueWait::Blocked { .. })
        ),
        "R2 waits on R1 again"
    );
}

/// The lines on `on`'s thread that record a move the queue made.
async fn moves_of(work: &WorkGraph, on: &WorkNode) -> Vec<WorkNode> {
    let writer = given().queue.writes_as;
    let head = work.head().await.expect("head");
    head.sources_into(&on.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| {
            node.author.as_str() == writer
                && matches!(node.change, Some(hylla_work::BoardChange::Moved { .. }))
        })
        .collect()
}

/// When `id`'s current version landed.
async fn landed(work: &WorkGraph, id: &NodeId) -> hylla_model::Snapshot {
    work.head()
        .await
        .expect("head")
        .version(id)
        .expect("version")
        .window
        .snapshot_start
}

/// Moves `a` to Done and releases it under `rules`, as a board move does.
async fn done_and_released(work: &WorkGraph, a: &WorkNode, rules: QueueRules<'_>) {
    let done = work
        .move_card(a, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&done.id, "orch", rules)
        .await
        .expect("released");
}

/// `b` stands as it did: no new version, and no move recorded on it.
async fn stays(work: &WorkGraph, b: &WorkNode) {
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.uuid, b.uuid, "no new version: {now:?}");
    assert!(moves_of(work, b).await.is_empty(), "no move");
}

/// The move the queue records for a card it moved from `from` to Running.
fn moved_from(from: &str) -> Option<hylla_work::BoardChange> {
    Some(hylla_work::BoardChange::Moved {
        from: from.to_owned(),
        to: "running".to_owned(),
        position: None,
        revealed: false,
        concealed: false,
    })
}

/// A card in Ready whose row waits on a card moves to Running in the write after that
/// blocker's move to Done: written as the queue, with one move line sent to no one, beside
/// the one line that hands its row over.
/// Red: in `QueueWrite::release`, delete the loop that calls `self.enter(card)?`.
#[tokio::test]
async fn a_card_freed_by_its_blocker_reaching_done_moves_to_running_in_that_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    assign(&work, &b, Some("b-an1"), Some(1), vec![a.id.clone()]).await;

    let moved = Board::new(&work, &settings)
        .place_outcome(&a, &orch(), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.queue_push_failed, None);
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert_eq!(now.author.as_str(), "queue");
    let recorded = moves_of(&work, &b).await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].change, moved_from("ready"));
    assert_eq!(
        recorded[0].body,
        "Moved from Ready to Running: nothing it waits on is open."
    );
    assert!(
        recorded[0].to.is_empty(),
        "sent to no one: {:?}",
        recorded[0]
    );
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    let at = landed(&work, &b.id).await;
    assert_eq!(landed(&work, &recorded[0].id).await, at, "one write");
    assert_eq!(landed(&work, &said[0].id).await, at, "one write");
}

/// A card with another blocker still open stays where it is, and no one is told of it.
/// Red: in `frees_its_card`, change `Ok(open_blockers(view, record)?.is_none())` to
/// `Ok(true)`.
#[tokio::test]
async fn a_card_with_another_blocker_open_stays_where_it_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let c = card(&work, "c").await;
    let b = card(&work, "b").await;
    assign(
        &work,
        &b,
        Some("b-an1"),
        Some(1),
        vec![a.id.clone(), c.id.clone()],
    )
    .await;

    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
    assert!(lines(&work, &b).await.is_empty());
}

/// A freed card in Backlog moves too, and its row is handed over in the same write, which
/// reads the card where the write leaves it.
/// Red: in `place_wait`, change `view.column_of(&record.card)?` to
/// `head.column_of(&record.card)?`.
#[tokio::test]
async fn a_freed_card_in_backlog_moves_and_is_handed_over_in_the_same_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card_in(&work, "b", "backlog").await;
    assign(&work, &b, Some("b-an1"), Some(1), vec![a.id.clone()]).await;

    done_and_released(&work, &a, given().rules()).await;
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    let recorded = moves_of(&work, &b).await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].change, moved_from("backlog"));
    let said = lines(&work, &b).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].to, ["b-an1"]);
    assert_eq!(
        landed(&work, &said[0].id).await,
        landed(&work, &b.id).await,
        "one write"
    );
}

/// A freed card in a column that waits on the person stays there: it is his to move once
/// he has answered. Its row is freed and its assignee handed over exactly as with no column
/// declared. Under a ticket moved into Running, such a card stays too.
/// Red: in `frees_its_card`, delete the `rules.columns.needs_human(&column)` condition.
#[tokio::test]
async fn a_freed_card_waiting_on_the_person_stays_and_its_row_is_freed() {
    let mut seen = Vec::new();
    for moves_into in [Some("running"), None] {
        let dir = tempfile::tempdir().expect("tempdir");
        let (work, settings) = seeded(&dir).await;
        let mut queue = shipped_board_queue().expect("the seed");
        queue.moves_into = moves_into.map(str::to_owned);
        settings
            .setting_set(
                hylla_settings::BOARD_QUEUE_KEY,
                &serde_json::to_value(&queue).expect("json"),
            )
            .await
            .expect("declared");
        let a = card(&work, "a").await;
        let b = waiting_in(&work, &a, "waiting_on_human").await;

        let moved = Board::new(&work, &settings)
            .place_outcome(&a, &orch(), "done", None)
            .await
            .expect("moved");
        assert_eq!(moved.queue_push_failed, None);
        assert_eq!(moved.queue_warning, None);
        stays(&work, &b).await;
        let next = next_of(&work, "b-an1").await;
        let NextWork::Waiting(rows) = &next else {
            panic!("{moves_into:?}: {next:?}");
        };
        assert!(
            !matches!(&rows[0].1, QueueWait::Blocked { .. }),
            "{moves_into:?}: freed, {next:?}"
        );
        seen.push((
            lines(&work, &b).await.len(),
            told_on(&work, &b, "b-an1").await.len(),
            format!("{:?}", rows[0].1),
        ));
    }
    assert_eq!(seen[0], seen[1], "handed over as with no column declared");

    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let t = card_in(&work, "t", "backlog").await;
    let asks = card_under(&work, "asks", "waiting_on_human", &t).await;
    assign(&work, &asks, Some("b-an1"), Some(1), Vec::new()).await;
    let moved = into_running(&work, &settings, &t).await;
    assert!(moved.entered.is_empty(), "{:?}", moved.entered);
    stays(&work, &asks).await;
}

/// The assignee's own move of its card to Done finishes its row in that write, and the
/// queue's write after it moves the card that row held: the move's own write moves no
/// other card.
/// Red: in `WorkGraph::finish_on_move`, delete `write.may_move = false;`.
#[tokio::test]
async fn the_assignees_move_frees_a_card_that_the_next_write_moves() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Chain { a, b, r1, .. } = chain(&work).await;
    let me = named("b-an1");

    let moved = Board::new(&work, &settings)
        .place_outcome_speaking(&a, &me, Some(&me), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.finished, vec![r1.id.clone()]);
    assert_eq!(moved.queue_push_failed, None);
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert_eq!(now.author.as_str(), "queue");
    assert_eq!(moves_of(&work, &b).await.len(), 1);
    assert!(
        landed(&work, &b.id).await > landed(&work, &r1.id).await,
        "a write after the finish"
    );
}

/// A reported finish moves the card it frees in the report's own write.
/// Red: in `QueueWrite::follow_report`, set `self.may_move = false;` before it releases
/// `id`.
#[tokio::test]
async fn a_reported_finish_moves_the_card_it_frees_in_the_reports_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    let duty = assign(&work, &a, Some("r1"), Some(1), Vec::new()).await;
    assign(&work, &b, Some("b-an1"), Some(1), vec![duty.id.clone()]).await;

    let done = finish(&work, "r1", &duty).await;
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert_eq!(landed(&work, &b.id).await, landed(&work, &done.id).await);
    assert_eq!(lines(&work, &b).await.len(), 1);
}

/// A freed card already in Running is not written again: its row is handed over by its
/// one line, and no move is recorded.
/// Red: in `QueueWrite::enter`, delete the `if from == into` return.
#[tokio::test]
async fn a_freed_card_already_in_running_is_handed_over_and_not_moved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card_in(&work, "b", "running").await;
    assign(&work, &b, Some("b-an1"), Some(1), vec![a.id.clone()]).await;

    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
    assert_eq!(lines(&work, &b).await.len(), 1);
}

/// With no `moves_into` declared, the last release hands the freed row over and moves no
/// card: B stays in Ready, unchanged, with no move line, and b-an1 gets one line.
/// Red: in `QueueWrite::target`, return `Some("running")` when `moves_into` is `None`.
#[tokio::test]
async fn with_no_moves_into_the_release_hands_the_row_over_and_moves_no_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    let row = assign(&work, &b, Some("b-an1"), Some(1), vec![a.id.clone()]).await;
    let mut absent = given();
    absent.queue.moves_into = None;

    done_and_released(&work, &a, absent.rules()).await;
    stays(&work, &b).await;
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("ready"));
    assert_eq!(lines(&work, &b).await.len(), 1);
    assert_eq!(told_on(&work, &b, "b-an1").await.len(), 1);
    let next = next_of(&work, "b-an1").await;
    assert!(
        matches!(&next, NextWork::Next(next) if next.id == row.id),
        "{next:?}"
    );
}

/// A card waiting on `a` in `column`, its row b-an1's, ranked and waiting.
async fn waiting_in(work: &WorkGraph, a: &WorkNode, column: &str) -> WorkNode {
    let b = card_in(work, "b", column).await;
    assign(work, &b, Some("b-an1"), Some(1), vec![a.id.clone()]).await;
    b
}

/// A freed card in Done stays there, on a board that settles no column, so only the
/// column's release keeps it.
/// Red: in `frees_its_card`, delete the `released_columns.contains(&column)` condition.
#[tokio::test]
async fn a_freed_card_in_done_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "done").await;
    let unsettled = Given {
        settled: BoardSettled {
            settled_columns: Vec::new(),
        },
        ..given()
    };
    done_and_released(&work, &a, unsettled.rules()).await;
    stays(&work, &b).await;
}

/// A freed card in Deferred stays there: only the person rules on deferred work.
/// Red: in `frees_its_card`, delete the `settled_columns.contains(&column)` condition.
#[tokio::test]
async fn a_freed_card_in_deferred_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "deferred").await;
    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
}

/// A freed card in a column whose cards are the person's alone stays there.
/// Red: in `frees_its_card`, delete the `view.sees_card(&record.card)? != Some(true)`
/// condition.
#[tokio::test]
async fn a_freed_card_in_a_private_column_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "secret").await;
    done_and_released(&work, &a, hiding("secret").rules()).await;
    stays(&work, &b).await;
}

/// A card whose freed row is on hold stays where it is.
/// Red: in `frees_its_card`, delete the condition that the row's state means waiting.
#[tokio::test]
async fn a_card_whose_freed_row_is_held_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    work.assignment_set(
        set_of(&b.id, Some("b-an1"), Some(1), held(), vec![a.id.clone()]),
        None,
        quiet().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("held");
    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
}

/// A card whose freed row has no assignee stays where it is.
/// Red: in `frees_its_card`, delete the condition on the row's assignee.
#[tokio::test]
async fn a_card_whose_freed_row_has_no_assignee_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    assign(&work, &b, None, Some(1), vec![a.id.clone()]).await;
    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
}

/// A card whose freed row has no place in the queue stays where it is.
/// Red: in `frees_its_card`, delete the `record.rank.is_none()` condition.
#[tokio::test]
async fn a_card_whose_freed_row_has_no_rank_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    assign(&work, &b, Some("b-an1"), None, vec![a.id.clone()]).await;
    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
}

/// An archived card whose row a release frees stays in the archive.
/// Red: in `frees_its_card`, delete the `.archived` condition.
#[tokio::test]
async fn an_archived_card_whose_row_is_freed_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "ready").await;
    let b = work.archive_card(&b, orch()).await.expect("archived");
    done_and_released(&work, &a, given().rules()).await;
    stays(&work, &b).await;
}

/// A queue that does not declare the `released` event moves no card on a release.
/// Red: in `QueueWrite::release`, drop `rules.queue.triggers.contains(&cause.trigger)`
/// from `moving`.
#[tokio::test]
async fn a_release_under_an_undeclared_released_event_moves_no_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "ready").await;
    let mut less = given();
    less.queue
        .triggers
        .retain(|trigger| *trigger != QueueTrigger::Released);
    done_and_released(&work, &a, less.rules()).await;
    stays(&work, &b).await;
}

/// Every agent with work on a moved card is handed what it does next: the row the release
/// freed, and a row there that waited on nothing but the card's column.
/// Red: in `QueueWrite::release`, delete the loop that adds the assignee of each row on a
/// card this write moved.
#[tokio::test]
async fn every_agent_with_work_on_a_moved_card_is_handed_its_next_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = card_in(&work, "b", "backlog").await;
    for (duty, who, blocked_by) in [
        ("build", "b-an1", vec![a.id.clone()]),
        ("check", "b-an2", Vec::new()),
    ] {
        work.assignment_set(
            AssignmentSet {
                duty: Some(duty.to_owned()),
                ..set_of(&b.id, Some(who), Some(1), waiting(), blocked_by)
            },
            None,
            quiet().rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    }

    done_and_released(&work, &a, given().rules()).await;
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    for who in ["b-an1", "b-an2"] {
        let told = told_on(&work, &b, who).await;
        assert_eq!(told.len(), 1, "{who}: {told:?}");
    }
}

/// A release said twice moves a freed card once, and the second writes nothing.
/// Red: in `QueueWrite::enter`, delete the `if from == into` return.
#[tokio::test]
async fn a_release_said_twice_moves_a_freed_card_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "ready").await;
    let done = work
        .move_card(&a, orch(), "done", &columns())
        .await
        .expect("moved");
    work.queue_released(&done.id, "orch", given().rules())
        .await
        .expect("released");
    let mark = work.high_water().await.expect("mark");
    work.queue_released(&done.id, "orch", given().rules())
        .await
        .expect("released again");
    assert_eq!(work.high_water().await.expect("mark"), mark, "no write");
    assert_eq!(moves_of(&work, &b).await.len(), 1);
}

/// A card a person moves away after the queue moved it stays where he put it: archiving
/// its blocker, or moving the card between columns that release nothing, frees nothing new.
/// Red: in `Board::release_after`, change the `Freed::InPlace` arm to `true`.
#[tokio::test]
async fn a_freed_card_moved_away_stays_when_its_blocker_is_archived() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let board = Board::new(&work, &settings);
    let a = card(&work, "a").await;
    let b = waiting_in(&work, &a, "ready").await;
    let done = board
        .place_outcome(&a, &orch(), "done", None)
        .await
        .expect("moved");
    let moved = work.node(&b.id).await.expect("the card");
    assert_eq!(moved.column.as_deref(), Some("running"), "control");

    let back = board
        .place_outcome(&moved, &orch(), "backlog", None)
        .await
        .expect("moved back");
    assert_eq!(back.queue_push_failed, None);
    let archived = board
        .archive_outcome(&done.card, &orch(), true)
        .await
        .expect("archived");
    assert_eq!(archived.queue_push_failed, None);
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("backlog"));
    assert_eq!(moves_of(&work, &b).await.len(), 1, "the first move only");
}

/// A card whose own finished duty frees another row on it stays where it was put when it
/// is released again.
/// Red: in `QueueWrite::release`, delete `&& record.card != *node`.
#[tokio::test]
async fn a_card_released_again_stays_where_it_was_put() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let b = card(&work, "b").await;
    let build = assign(&work, &b, Some("r1"), Some(1), Vec::new()).await;
    work.assignment_set(
        AssignmentSet {
            duty: Some("check".to_owned()),
            ..set_of(
                &b.id,
                Some("b-an1"),
                Some(1),
                waiting(),
                vec![build.id.clone()],
            )
        },
        None,
        quiet().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("assigned");
    finish(&work, "r1", &build).await;
    let moved = work.node(&b.id).await.expect("the card");
    assert_eq!(moved.column.as_deref(), Some("running"), "control");

    let back = work
        .move_card(&moved, orch(), "ready", &columns())
        .await
        .expect("moved back");
    work.queue_released(&back.id, "orch", given().rules())
        .await
        .expect("released");
    let now = work.node(&back.id).await.expect("the card");
    assert_eq!(now.uuid, back.uuid, "no new version: {now:?}");
    assert_eq!(moves_of(&work, &b).await.len(), 1, "the first move only");
}

/// A freed card whose assignee is busy on other work still moves, and that assignee gets
/// no line naming it.
/// Red: in `QueueWrite::release`, push a card to `entering` only when `self.owed` of the
/// row's assignee answers that row.
#[tokio::test]
async fn a_freed_card_whose_assignee_is_busy_moves_and_sends_no_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    started_on(&work, "busy", "b-an1").await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    assign(&work, &b, Some("b-an1"), Some(2), vec![a.id.clone()]).await;

    done_and_released(&work, &a, given().rules()).await;
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert_eq!(moves_of(&work, &b).await.len(), 1);
    assert!(lines(&work, &b).await.is_empty());
}

/// A freed card moves while its assignee has better-ranked free work, and the one line
/// that assignee gets names that work, not the card.
/// Red: as for `a_freed_card_whose_assignee_is_busy_moves_and_sends_no_line`.
#[tokio::test]
async fn a_freed_card_moves_and_its_assignee_is_told_of_its_better_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let better = card(&work, "better").await;
    let top = assign(&work, &better, Some("b-an1"), Some(1), Vec::new()).await;
    let a = card(&work, "a").await;
    let b = card(&work, "b").await;
    assign(&work, &b, Some("b-an1"), Some(2), vec![a.id.clone()]).await;

    done_and_released(&work, &a, given().rules()).await;
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert!(lines(&work, &b).await.is_empty());
    let said = lines(&work, &better).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].body.contains(top.id.as_str()), "{}", said[0].body);
}

/// A declared column the board does not declare, or one whose cards are the person's alone,
/// stops no work: a board move to Done and an agent's reported finish both land, the freed
/// card stays where it is, its assignee is handed its row as with no column declared, and
/// the move's outcome warns, naming the setting and the column.
/// Red: in `QueueWrite::target`, delete `&& self.rules.moves_into_fault().is_none()`.
#[tokio::test]
async fn a_column_no_card_may_enter_moves_no_card_and_warns() {
    for (into, why) in [
        ("nowhere", "not a column the board declares"),
        ("drafts", "the person's alone"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let (work, settings) = seeded(&dir).await;
        let mut queue = shipped_board_queue().expect("the seed");
        queue.eligible_columns.push(into.to_owned());
        queue.moves_into = Some(into.to_owned());
        settings
            .setting_set(
                hylla_settings::BOARD_QUEUE_KEY,
                &serde_json::to_value(&queue).expect("json"),
            )
            .await
            .expect("declared");
        let a = card(&work, "a").await;
        let b = waiting_in(&work, &a, "ready").await;

        let moved = Board::new(&work, &settings)
            .place_outcome(&a, &orch(), "done", None)
            .await
            .expect("moved");
        assert_eq!(moved.queue_push_failed, None, "{into}");
        let warned = moved.queue_warning.expect(into);
        for named in ["moves_into", into, why] {
            assert!(warned.contains(named), "{into}: {named}: {warned}");
        }
        stays(&work, &b).await;
        assert_eq!(
            told_on(&work, &b, "b-an1").await.len(),
            1,
            "{into}: handed over"
        );

        // An agent's finish that frees a card, under the same rules.
        let columns = hylla_work::board_columns(&settings).await.expect("columns");
        let rules = Given {
            queue,
            sight: Sight::new(Reader::Agent, columns.private()),
            columns,
            ..given()
        };
        let (c, r1) = started_on(&work, "c", "r1").await;
        let d = card(&work, "d").await;
        assign(&work, &d, Some("b-an2"), Some(1), vec![r1.id.clone()]).await;
        work.assignment_report(
            "r1",
            &r1.id,
            r1.version,
            &finished(),
            None,
            rules.rules(),
            &limits(),
        )
        .await
        .unwrap_or_else(|e| panic!("{into}: the finish lands: {e}"));
        assert_eq!(
            means_of(&row_now(&work, &r1.id).await),
            QueueStateMeans::Finished
        );
        stays(&work, &d).await;
        assert_eq!(
            told_on(&work, &d, "b-an2").await.len(),
            1,
            "{into}: handed over"
        );
        assert_eq!(
            work.node(&c.id).await.expect("c").column.as_deref(),
            Some("ready")
        );
    }
}

/// A move into Done that frees no row warns of nothing, though the queue's declared column
/// takes no card: no card would have moved.
/// Red: in `Board::land_move`, delete the `move_would_start_work` condition.
#[tokio::test]
async fn a_move_that_frees_nothing_warns_of_no_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let mut queue = shipped_board_queue().expect("the seed");
    queue.eligible_columns.push("nowhere".to_owned());
    queue.moves_into = Some("nowhere".to_owned());
    settings
        .setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&queue).expect("json"),
        )
        .await
        .expect("declared");
    let lone = card(&work, "lone").await;
    let a = card(&work, "a").await;
    waiting_in(&work, &a, "ready").await;

    let quiet = Board::new(&work, &settings)
        .place_outcome(&lone, &orch(), "done", None)
        .await
        .expect("moved");
    assert_eq!(quiet.queue_warning, None, "nothing waits on it");
    let moved = Board::new(&work, &settings)
        .place_outcome(&a, &orch(), "done", None)
        .await
        .expect("moved");
    assert!(moved.queue_warning.is_some(), "control: a row waits on it");
}

/// A free card under a closed sub-ticket (archived, or in a column that settles or releases
/// work) stays when the top ticket enters Running, with everything under it; under an open
/// grouping card it still moves.
/// Red: in `QueueWrite::descend`, delete `&& !closed(&view, &child)?`.
#[tokio::test]
async fn a_free_card_under_a_closed_sub_ticket_stays() {
    for (column, archived, moves) in [
        ("deferred", false, false),
        ("done", false, false),
        ("backlog", true, false),
        ("backlog", false, true),
    ] {
        let case = format!("{column}, archived {archived}");
        let dir = tempfile::tempdir().expect("tempdir");
        let (work, settings) = seeded(&dir).await;
        let t = card_in(&work, "t", "backlog").await;
        let mut sub = card_under(&work, "sub", column, &t).await;
        let free = card_under(&work, "free", "backlog", &sub).await;
        assign(&work, &free, Some("b-an1"), Some(1), Vec::new()).await;
        if archived {
            sub = work.archive_card(&sub, orch()).await.expect("archived");
        }

        let moved = into_running(&work, &settings, &t).await;
        if moves {
            assert_eq!(moved.entered, vec![free.id.clone()], "{case}");
        } else {
            assert!(moved.entered.is_empty(), "{case}: {:?}", moved.entered);
            stays(&work, &free).await;
        }
        stays(&work, &sub).await;
    }
}

/// A grouping card under the ticket that cannot be read is passed over: nothing under it
/// moves, and the free card beside it still moves with the ticket.
/// Red: in `QueueWrite::grouping_closed`, return `closed(view, card)` unjudged.
#[tokio::test]
async fn an_unreadable_grouping_card_under_a_ticket_stops_only_what_is_under_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let t = card_in(&work, "t", "backlog").await;
    let beside = card_under(&work, "beside", "backlog", &t).await;
    assign(&work, &beside, Some("b-an1"), Some(1), Vec::new()).await;
    let group = card_under(&work, "group", "ready", &t).await;
    let under = card_under(&work, "under", "backlog", &group).await;
    assign(&work, &under, Some("b-an2"), Some(1), Vec::new()).await;
    store_content(
        &dir,
        group.id.as_str(),
        "json_set(content, '$.archived', 'not a flag')",
    );

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.queue_warning, None, "{moved:?}");
    assert_eq!(moved.entered, vec![beside.id.clone()]);
    stays(&work, &under).await;
}

/// A card in `column` under `parent`.
async fn card_under(work: &WorkGraph, key: &str, column: &str, parent: &WorkNode) -> WorkNode {
    work.create_card_referencing(
        NewCard {
            key: key.to_owned(),
            author: orch(),
            title: format!("Title of {key}"),
            column: column.to_owned(),
            body: "body".to_owned(),
            to: Vec::new(),
        },
        &columns(),
        &limits(),
        Vec::new(),
        &[],
        Some(&parent.id),
    )
    .await
    .expect("card")
}

/// A ticket T in Backlog with no row; A under it in Backlog, with a free row of b-an1's;
/// and B under it in Backlog, b-an2's row waiting on A.
struct Ticket {
    t: WorkNode,
    a: WorkNode,
    b: WorkNode,
}

async fn ticket(work: &WorkGraph) -> Ticket {
    let t = card_in(work, "t", "backlog").await;
    let a = card_under(work, "a", "backlog", &t).await;
    let b = card_under(work, "b", "backlog", &t).await;
    assign(work, &a, Some("b-an1"), Some(1), Vec::new()).await;
    assign(work, &b, Some("b-an2"), Some(1), vec![a.id.clone()]).await;
    Ticket { t, a, b }
}

/// Moves `card` into Running as orch, through the board.
async fn into_running(work: &WorkGraph, settings: &SettingsDb, card: &WorkNode) -> MoveOutcome {
    Board::new(work, settings)
        .place_outcome(card, &orch(), "running", None)
        .await
        .expect("moved")
}

/// Moving a ticket into Running moves its free card in the same write, written as the
/// queue, and leaves the card that waits on it: only A is in Running, and the move lists it.
/// Red: in `Board::land_move`, make the `Joined::Enter` arm build `None`. Also red: in
/// `frees_its_card`, change `Ok(open_blockers(view, record)?.is_none())` to `Ok(true)`,
/// and B moves too.
#[tokio::test]
async fn a_ticket_moved_to_running_takes_its_free_card_in_the_same_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Ticket { t, a, b } = ticket(&work).await;

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.queue_push_failed, None);
    assert_eq!(moved.entered, vec![a.id.clone()]);
    assert_eq!(moved.card.column.as_deref(), Some("running"));
    let now = work.node(&a.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert_eq!(now.author.as_str(), "queue");
    let recorded = moves_of(&work, &a).await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].change, moved_from("backlog"));
    assert_eq!(
        recorded[0].body,
        "Moved from Backlog to Running: its ticket moved to Running."
    );
    assert!(recorded[0].to.is_empty(), "sent to no one");
    assert_eq!(
        landed(&work, &a.id).await,
        landed(&work, &t.id).await,
        "one write"
    );
    stays(&work, &b).await;
}

/// The whole domino: once the ticket is in Running, A's assignee moves A to Done, which
/// finishes its row, and the queue's write after it moves B, which waited on A, and hands
/// b-an2 its line.
/// Red: in `QueueWrite::release`, delete the loop that calls `self.enter(card)?`.
#[tokio::test]
async fn a_ticket_s_card_moved_to_done_moves_the_card_that_waited_on_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Ticket { t, a, b } = ticket(&work).await;
    into_running(&work, &settings, &t).await;
    start(&work, "b-an1", &now(&work, &a).await).await;
    stays(&work, &b).await;

    let me = named("b-an1");
    let a_now = work.node(&a.id).await.expect("the card");
    let moved = Board::new(&work, &settings)
        .place_outcome_speaking(&a_now, &me, Some(&me), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.queue_push_failed, None);
    assert_eq!(moved.finished.len(), 1, "{moved:?}");
    let now = work.node(&b.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    assert_eq!(moves_of(&work, &b).await.len(), 1);
    assert_eq!(told_on(&work, &b, "b-an2").await.len(), 1);
}

/// A card under the ticket with no row stays where it is, and so does the card with no row
/// under it.
/// Red: in `QueueWrite::descend`, change `if frees {` to `if frees || !has_work {`.
#[tokio::test]
async fn a_card_under_a_ticket_with_no_row_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Ticket { t, a, .. } = ticket(&work).await;
    let bare = card_under(&work, "bare", "backlog", &t).await;
    let leaf = card_under(&work, "leaf", "backlog", &bare).await;

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.entered, vec![a.id.clone()]);
    stays(&work, &bare).await;
    stays(&work, &leaf).await;
}

/// A card with no row in the middle only groups: it is looked through and stays, and the
/// free card under it moves.
/// Red: in `QueueWrite::descend`, delete the loop that calls `self.descend(card)?` for
/// each card in `grouping`.
#[tokio::test]
async fn a_grouping_card_in_the_middle_is_looked_through_and_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let t = card_in(&work, "t", "backlog").await;
    let middle = card_under(&work, "middle", "backlog", &t).await;
    let deeper = card_under(&work, "deeper", "backlog", &middle).await;
    let g = card_under(&work, "g", "backlog", &deeper).await;
    assign(&work, &g, Some("b-an1"), Some(1), Vec::new()).await;

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.entered, vec![g.id.clone()]);
    let now = work.node(&g.id).await.expect("the card");
    assert_eq!(now.column.as_deref(), Some("running"));
    stays(&work, &middle).await;
    stays(&work, &deeper).await;
}

/// A nested ticket moves at every depth: C under T and G under C, each with a free row,
/// both move, C first.
/// Red: in `QueueWrite::enter`, delete `self.descend(card)?;`.
#[tokio::test]
async fn a_nested_ticket_moves_its_free_cards_at_every_depth() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let t = card_in(&work, "t", "backlog").await;
    let c = card_under(&work, "c", "backlog", &t).await;
    let g = card_under(&work, "g", "backlog", &c).await;
    assign(&work, &c, Some("b-an1"), Some(1), Vec::new()).await;
    assign(&work, &g, Some("b-an2"), Some(1), Vec::new()).await;

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.entered, vec![c.id.clone(), g.id.clone()]);
    for card in [&c, &g] {
        let now = work.node(&card.id).await.expect("the card");
        assert_eq!(now.column.as_deref(), Some("running"), "{}", card.id);
    }
}

/// A parent the queue moves itself, once what it waits on is done, takes its free card in
/// the same queue write.
/// Red: in `QueueWrite::enter`, delete `self.descend(card)?;`.
#[tokio::test]
async fn a_parent_the_queue_moves_takes_its_free_card_in_that_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let x = card(&work, "x").await;
    let p = card_in(&work, "p", "backlog").await;
    assign(&work, &p, Some("b-an1"), Some(1), vec![x.id.clone()]).await;
    let a = card_under(&work, "a", "backlog", &p).await;
    assign(&work, &a, Some("b-an2"), Some(1), Vec::new()).await;

    let moved = Board::new(&work, &settings)
        .place_outcome(&x, &orch(), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.queue_push_failed, None);
    assert!(
        moved.entered.is_empty(),
        "the move into Done moves none itself"
    );
    for card in [&p, &a] {
        let now = work.node(&card.id).await.expect("the card");
        assert_eq!(now.column.as_deref(), Some("running"), "{}", card.id);
    }
    assert_eq!(
        landed(&work, &p.id).await,
        landed(&work, &a.id).await,
        "one queue write"
    );
    assert_eq!(told_on(&work, &a, "b-an2").await.len(), 1);
}

/// A parent the queue moves itself looks through a card under it with no work on it: the
/// free card under that one moves in the same queue write, and the card between stays.
/// Red: in `WorkGraph::queue_view_of`, call `self.narrow_head(` in place of
/// `self.narrow_head_up(`.
#[tokio::test]
async fn a_parent_the_queue_moves_looks_through_a_grouping_card_under_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let x = card(&work, "x").await;
    let p = card_in(&work, "p", "backlog").await;
    assign(&work, &p, Some("b-an1"), Some(1), vec![x.id.clone()]).await;
    let middle = card_under(&work, "middle", "backlog", &p).await;
    let a = card_under(&work, "a", "backlog", &middle).await;
    assign(&work, &a, Some("b-an2"), Some(1), Vec::new()).await;

    let moved = Board::new(&work, &settings)
        .place_outcome(&x, &orch(), "done", None)
        .await
        .expect("moved");
    assert_eq!(moved.queue_push_failed, None);
    for card in [&p, &a] {
        let now = work.node(&card.id).await.expect("the card");
        assert_eq!(now.column.as_deref(), Some("running"), "{}", card.id);
    }
    assert_eq!(
        landed(&work, &p.id).await,
        landed(&work, &a.id).await,
        "one queue write"
    );
    stays(&work, &middle).await;
}

/// The queue's own move of a freed parent judges a grouping card under it as a person's move
/// of the ticket does: a free card under a grouping card that is Deferred, Done or archived
/// stays, with the grouping card; under an open grouping card it moves with the parent.
/// Red: in `QueueWrite::release`, delete `self.read_grouping(&entering).await?;`.
#[tokio::test]
async fn a_parent_the_queue_moves_leaves_a_free_card_under_a_closed_grouping_card() {
    for (column, archived, moves) in [
        ("deferred", false, false),
        ("done", false, false),
        ("backlog", true, false),
        ("backlog", false, true),
    ] {
        let case = format!("{column}, archived {archived}");
        let dir = tempfile::tempdir().expect("tempdir");
        let (work, settings) = seeded(&dir).await;
        let x = card(&work, "x").await;
        let p = card_in(&work, "p", "backlog").await;
        assign(&work, &p, Some("b-an1"), Some(1), vec![x.id.clone()]).await;
        let mut group = card_under(&work, "group", column, &p).await;
        let free = card_under(&work, "free", "backlog", &group).await;
        assign(&work, &free, Some("b-an2"), Some(1), Vec::new()).await;
        if archived {
            group = work.archive_card(&group, orch()).await.expect("archived");
        }

        let moved = Board::new(&work, &settings)
            .place_outcome(&x, &orch(), "done", None)
            .await
            .expect("moved");
        assert_eq!(moved.queue_push_failed, None, "{case}");
        let parent = work.node(&p.id).await.expect("the parent");
        assert_eq!(parent.column.as_deref(), Some("running"), "{case}: control");
        if moves {
            let now = work.node(&free.id).await.expect("the card");
            assert_eq!(now.column.as_deref(), Some("running"), "{case}");
            assert_eq!(
                landed(&work, &p.id).await,
                landed(&work, &free.id).await,
                "{case}: one queue write"
            );
        } else {
            stays(&work, &free).await;
        }
        stays(&work, &group).await;
    }
}

/// A parent freed by a finish set through the assignment write takes its free card in that
/// write.
/// Red: in `QueueWrite::enter`, delete `self.descend(card)?;`.
#[tokio::test]
async fn a_parent_freed_by_an_assignment_write_takes_its_free_card_in_that_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let x = card(&work, "x").await;
    let r = assign(&work, &x, Some("r1"), Some(1), Vec::new()).await;
    let p = card_in(&work, "p", "backlog").await;
    assign(&work, &p, Some("b-an1"), Some(1), vec![r.id.clone()]).await;
    let a = card_under(&work, "a", "backlog", &p).await;
    assign(&work, &a, Some("b-an2"), Some(1), Vec::new()).await;

    let done = rewrite(&work, &r, Some("r1"), finished(), Vec::new())
        .await
        .expect("finished");
    for card in [&p, &a] {
        let now = work.node(&card.id).await.expect("the card");
        assert_eq!(now.column.as_deref(), Some("running"), "{}", card.id);
    }
    assert_eq!(
        landed(&work, &a.id).await,
        landed(&work, &done.id).await,
        "the assignment's own write"
    );
}

/// The ticket's move hands A's assignee one line, under the released event, made by the
/// mover.
/// Red: in `WorkGraph::enter_on_move`, delete `write.hand_over_moved(&mut cause)?;`.
#[tokio::test]
async fn a_ticket_s_move_hands_its_moved_card_s_assignee_one_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let Ticket { t, a, .. } = ticket(&work).await;

    into_running(&work, &settings, &t).await;
    let told = told_on(&work, &a, "b-an1").await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].body.starts_with("Next work for b-an1"),
        "{}",
        told[0].body
    );
    assert_eq!(
        landed(&work, &told[0].id).await,
        landed(&work, &t.id).await,
        "one write"
    );
    let event = event_of(&work, &told[0]).await;
    assert_eq!(event.trigger, QueueTrigger::Released);
    assert_eq!(event.by, "orch");
    assert_eq!(
        event.source, None,
        "the ticket's new version is made by that write"
    );
}

/// A held card under the ticket stays, and a free card already in Running is not written
/// again.
/// Red: in `frees_its_card`, delete the condition that the row's state means waiting; or in
/// `QueueWrite::enter`, delete the `if from == into` return.
#[tokio::test]
async fn a_held_card_and_one_already_in_running_stay_under_a_ticket() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let t = card_in(&work, "t", "backlog").await;
    let stopped = card_under(&work, "stopped", "backlog", &t).await;
    work.assignment_set(
        set_of(&stopped.id, Some("b-an1"), Some(1), held(), Vec::new()),
        None,
        quiet().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("held");
    let there = card_under(&work, "there", "running", &t).await;
    assign(&work, &there, Some("b-an2"), Some(1), Vec::new()).await;

    let moved = into_running(&work, &settings, &t).await;
    assert!(moved.entered.is_empty(), "{:?}", moved.entered);
    stays(&work, &stopped).await;
    stays(&work, &there).await;
}

/// Only a move into the queue's declared column takes cards along: a move into Ready, a
/// restore of a ticket that stands in Running, and a move of an archived ticket into
/// Running each move none.
/// Red: in `Board::land_move`, test `queue.eligible_columns.contains(&into)` in place of
/// `moves_into`; or delete `!card.archived &&` there. The restore case is a guard: its red
/// adds a call, `enter_on_move` from `Board::archive_outcome`.
#[tokio::test]
async fn a_move_elsewhere_a_restore_and_an_archived_ticket_take_no_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let board = Board::new(&work, &settings);
    let under = async |key: &str, column: &str| {
        let t = card_in(&work, &format!("t-{key}"), column).await;
        let a = card_under(&work, &format!("a-{key}"), "backlog", &t).await;
        assign(&work, &a, Some("b-an1"), Some(1), Vec::new()).await;
        (t, a)
    };

    let (t, a) = under("ready", "backlog").await;
    let moved = board
        .place_outcome(&t, &orch(), "ready", None)
        .await
        .expect("moved");
    assert!(moved.entered.is_empty());
    stays(&work, &a).await;

    let (t, a) = under("restored", "running").await;
    let archived = board.archive(&t, &orch(), true).await.expect("archived");
    let restored = board
        .archive_outcome(&archived, &orch(), false)
        .await
        .expect("restored");
    assert!(restored.entered.is_empty());
    stays(&work, &a).await;

    let (t, a) = under("archived", "backlog").await;
    let archived = board.archive(&t, &orch(), true).await.expect("archived");
    let moved = into_running(&work, &settings, &archived).await;
    assert!(moved.entered.is_empty());
    stays(&work, &a).await;
}

/// With no `moves_into` declared, a ticket's move into Running moves no card under it.
/// A guard: no one-line change turns it red. Red, in three places: in `Board::land_move`,
/// take the `Joined::Enter` arm whenever `into` is `"running"`, and read `Some("running")`
/// for an absent `moves_into` in `WorkGraph::enter_on_move` and `QueueWrite::target`.
#[tokio::test]
async fn with_no_moves_into_a_ticket_s_move_takes_no_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let mut queue = shipped_board_queue().expect("the seed");
    queue.moves_into = None;
    settings
        .setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&queue).expect("json"),
        )
        .await
        .expect("declared");
    let Ticket { t, a, .. } = ticket(&work).await;

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.queue_push_failed, None);
    assert!(moved.entered.is_empty());
    stays(&work, &a).await;
    assert!(lines(&work, &a).await.is_empty());
}

/// A queue whose triggers leave out `released` moves no card under a ticket that enters
/// Running, as its own release then moves no freed card.
/// Red: in `WorkGraph::enter_on_move`, delete
/// `|| !rules.queue.triggers.contains(&QueueTrigger::Released)`.
#[tokio::test]
async fn a_queue_that_hands_out_nothing_on_a_release_moves_no_card_under_a_ticket() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings) = seeded(&dir).await;
    let mut queue = shipped_board_queue().expect("the seed");
    queue
        .triggers
        .retain(|trigger| *trigger != QueueTrigger::Released);
    settings
        .setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&queue).expect("json"),
        )
        .await
        .expect("declared");
    let Ticket { t, a, .. } = ticket(&work).await;

    let moved = into_running(&work, &settings, &t).await;
    assert_eq!(moved.queue_push_failed, None);
    assert!(moved.entered.is_empty());
    stays(&work, &a).await;
    assert!(lines(&work, &a).await.is_empty());
}

/// The shipped queue with each state under a word the seed does not use, declared in
/// the seed's order: waiting, active, held, finished.
fn own_words() -> Given {
    let mut own = given();
    for (state, word) in own
        .queue
        .states
        .iter_mut()
        .zip(["todo", "doing", "stuck", "over"])
    {
        state.name = word.to_owned();
    }
    own
}

/// A state the queue does not declare is refused with the states it does declare, read
/// from the queue's setting, in the same words whichever tool sent it.
/// Red: refuse it naming only the state sent.
#[tokio::test]
async fn an_undeclared_state_is_refused_with_the_declared_ones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let own = own_words();
    let on = card(&work, "undeclared-state").await;
    let row = work
        .assignment_set(
            set_of(
                &on.id,
                Some("b-an1"),
                Some(1),
                "todo".to_owned(),
                Vec::new(),
            ),
            None,
            own.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
    let want = "state \"running\" is not one the board's queue declares; it declares \
                \"todo\" (waiting), \"doing\" (active), \"stuck\" (held) and \"over\" \
                (finished)";

    let set = work
        .assignment_set(
            set_of(
                &on.id,
                Some("b-an1"),
                Some(1),
                "running".to_owned(),
                Vec::new(),
            ),
            Some(row.version),
            own.rules(),
            &known(),
            &limits(),
        )
        .await;
    let set = match set {
        Err(AssignmentError::Work(WorkError::BadAssignment { reason })) => reason,
        other => panic!("set: {other:?}"),
    };
    let reported = work
        .assignment_report(
            "b-an1",
            &row.id,
            row.version,
            "running",
            None,
            own.rules(),
            &limits(),
        )
        .await;
    let reported = match reported {
        Err(WorkError::BadAssignment { reason }) => reason,
        other => panic!("report: {other:?}"),
    };
    for (tool, said) in [("set", set), ("report", reported)] {
        assert_eq!(said, want, "{tool}");
    }
}

/// The line handing work over names the word the queue declares for a start, read from
/// the queue's setting.
/// Red: name only the report, with no state.
#[tokio::test]
async fn a_handover_line_names_the_declared_start_state() {
    for (rules, waiting, start) in [
        (given(), "queued", "started"),
        (own_words(), "todo", "doing"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let on = card(&work, "fresh").await;
        work.assignment_set(
            set_of(
                &on.id,
                Some("b-an1"),
                Some(1),
                waiting.to_owned(),
                Vec::new(),
            ),
            None,
            rules.rules(),
            &known(),
            &limits(),
        )
        .await
        .expect("assigned");
        let said = lines(&work, &on).await;
        assert_eq!(said.len(), 1, "{start}: {said:?}");
        let want = format!(
            "Call hylla_board_next to read it, then hylla_assignment_report with the state \
             \"{start}\" when you start."
        );
        assert!(said[0].body.contains(&want), "{start}: {}", said[0].body);
    }
}
