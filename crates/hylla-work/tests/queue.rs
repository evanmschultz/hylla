//! What an agent does next and how it is handed over, on real `work.db` files.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{
    BoardAliases, BoardNames, BoardQueue, QueueState, QueueStateMeans, QueueTrigger, SettingsDb,
    shipped_board_queue,
};
use hylla_test_support::lock::HeldWriteLock;
use hylla_work::{
    Assignment, AssignmentError, AssignmentSet, Author, Board, DeclaredColumns, NewCard,
    NewQuestion, NextWork, QueueEventSource, QueueRules, QueueWait, Reader, Sight, WorkEdgeKind,
    WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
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
}

impl Given {
    fn rules(&self) -> QueueRules<'_> {
        QueueRules {
            queue: &self.queue,
            sight: &self.sight,
            names: &self.names,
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
    }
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
    Given {
        sight: Sight::new(Reader::Agent, BTreeSet::from([column.to_owned()])),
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

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["ready", "running", "backlog", "done", "secret"]).expect("columns")
}

async fn card_in(work: &WorkGraph, key: &str, column: &str) -> WorkNode {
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
async fn assign(
    work: &WorkGraph,
    on: &WorkNode,
    who: Option<&str>,
    rank: Option<u32>,
    blocked_by: Vec<NodeId>,
) -> Assignment {
    work.assignment_set(
        set_of(&on.id, who, rank, waiting(), blocked_by),
        None,
        quiet().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("assignment")
}

/// A first write under the shipped queue.
async fn assign_live(work: &WorkGraph, on: &WorkNode, who: &str, rank: u32) -> Assignment {
    work.assignment_set(
        set_of(&on.id, Some(who), Some(rank), waiting(), Vec::new()),
        None,
        given().rules(),
        &known(),
        &limits(),
    )
    .await
    .expect("assignment")
}

/// A write over `was` under the shipped queue, keeping what it does not name.
async fn rewrite(
    work: &WorkGraph,
    was: &Assignment,
    who: Option<&str>,
    state: String,
    blocked_by: Vec<NodeId>,
) -> Result<Assignment, AssignmentError> {
    work.assignment_set(
        set_of(&was.record.card, who, was.record.rank, state, blocked_by),
        Some(was.version),
        given().rules(),
        &known(),
        &limits(),
    )
    .await
}

async fn report(
    work: &WorkGraph,
    who: &str,
    row: &Assignment,
    state: String,
    note: Option<&str>,
) -> Result<Assignment, WorkError> {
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
        .filter(|node| node.kind == WorkNodeKind::Comment && node.author.as_str() == writer)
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
    work.queue_event(&caused[0].to).await.expect("an event")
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
    assert_eq!(kept.record.blocked_by, [blocker.id.clone()]);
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
    assert_eq!(kept.record.blocked_by, [question.id.clone()]);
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
    assert_eq!(written.record.blocked_by, [secret.id.clone()]);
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
        head.version(&top.id).expect("row").window.version_start,
        head.version(&said[0].id)
            .expect("line")
            .window
            .version_start,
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
        head.version(&done.id).expect("row").window.version_start,
        head.version(&said[0].id)
            .expect("line")
            .window
            .version_start,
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
    assert_eq!(said.len(), 2, "{said:?}");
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
            .version_start,
        head.version(&moved.id).expect("row").window.version_start,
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
/// what it wrote: that name, or an alias of it, is refused as an assignee, and
/// a handover meeting it later fails loud rather than recording an offer no
/// line can reach.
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
        head.version(&done.id).expect("row").window.version_start,
        head.version(&said[0].id)
            .expect("line")
            .window
            .version_start,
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
    let start = |id: &NodeId| head.version(id).expect("row").window.version_start;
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
/// place for the top of its column, as any comment moves it (DL-616 item 1). The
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

/// Two handovers racing from one read land once: forced by a rival's lock, so
/// both read before either can write, and the loser is refused as drift, whole,
/// with no second line. A round the lock did not force still lands one line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_handovers_racing_land_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let rival = open(&dir).await;
    let (first, second) = (given(), given());
    let mut raced = 0;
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
            1 => raced += 1,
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
    assert!(raced > 0, "no round was a race, so nothing was proven");
}

/// A rival's write on the next row is no refusal of the report it races: the
/// report's version still stands, so the report is built again and lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rival_on_the_next_row_does_not_refuse_the_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let rival = open(&dir).await;
    let mut retried = 0;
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
        match edited {
            // The rival landed first over a row the report read, so the report
            // only stands because it was built again.
            Ok(_) => retried += 1,
            Err(lost) => assert!(matches!(lost, AssignmentError::Stale { .. }), "{lost:?}"),
        }
        assert_eq!(lines(&work, &after).await.len(), 1, "round {round}");
    }
    assert!(
        retried > 0,
        "no round had the rival land first, so nothing was proven"
    );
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
