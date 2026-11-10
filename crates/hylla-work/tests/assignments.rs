//! Assignments on real storage: owner, assignee and queue place live apart from
//! the card, so writing them disturbs nothing of the person's board until work
//! is handed over.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{BoardNames, BoardQueue, QueueStateMeans, shipped_board_queue};
use hylla_work::{
    Assignment, AssignmentError, AssignmentSet, Author, DeclaredColumns, NewCard, QueueRules,
    Reader, Sight, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind, board_order,
};
use uuid::Uuid;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade()).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// The shipped queue.
fn shipped() -> BoardQueue {
    shipped_board_queue().expect("the shipped queue")
}

/// The shipped queue declaring no event, so a write lands the row alone.
fn queue() -> BoardQueue {
    let mut quiet = shipped();
    quiet.triggers.clear();
    quiet
}

fn sight() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::new())
}

fn names() -> BoardNames {
    BoardNames::default()
}

fn rules<'a>(queue: &'a BoardQueue, sight: &'a Sight, names: &'a BoardNames) -> QueueRules<'a> {
    QueueRules {
        queue,
        sight,
        names,
    }
}

fn known() -> Vec<String> {
    ["b-an1", "b-an2", "b-an3", "b-oai3", "racer-a", "racer-b"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["ready", "backlog", "done"]).expect("columns")
}

async fn card_in(work: &WorkGraph, key: &str, column: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: orch(),
            title: format!("Title of {key}"),
            column: column.to_owned(),
            body: format!("Body of {key}"),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card")
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    card_in(work, key, "ready").await
}

fn set(card: &WorkNode, duty: Option<&str>, assignee: &str, rank: u32) -> AssignmentSet {
    AssignmentSet {
        card: card.id.clone(),
        duty: duty.map(str::to_owned),
        owner: Some("orch".to_owned()),
        assignee: Some(assignee.to_owned()),
        rank: Some(rank),
        state: "queued".to_owned(),
        blocked_by: Vec::new(),
        scope: format!("the whole scope of {}", duty.unwrap_or("the card")),
        author: orch(),
    }
}

async fn try_write(
    work: &WorkGraph,
    what: AssignmentSet,
    base: Option<Uuid>,
) -> Result<Assignment, AssignmentError> {
    let (declared, seen, named) = (queue(), sight(), names());
    work.assignment_set(
        what,
        base,
        rules(&declared, &seen, &named),
        &known(),
        &limits(),
    )
    .await
}

async fn write(work: &WorkGraph, what: AssignmentSet, base: Option<Uuid>) -> Assignment {
    try_write(work, what, base).await.expect("written")
}

/// A write over `base` under the shipped queue, so a handover fires.
async fn write_live(work: &WorkGraph, what: AssignmentSet, base: Option<Uuid>) -> Assignment {
    let (declared, seen, named) = (shipped(), sight(), names());
    work.assignment_set(
        what,
        base,
        rules(&declared, &seen, &named),
        &known(),
        &limits(),
    )
    .await
    .expect("written")
}

fn state(means: QueueStateMeans) -> String {
    shipped()
        .states
        .iter()
        .find(|s| s.means == means)
        .expect("declared")
        .name
        .clone()
}

/// An assignment leaves the card as it was: same version, no thread line, the
/// same place in its column, where any thread line would have moved it up.
#[tokio::test]
async fn assignment_keeps_board_order_and_card_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    card(&work, "second").await;
    let order = board_order(&work).await.expect("order");
    let head = work.head().await.expect("head");
    let latest = head.thread_latest(&first.id).expect("latest");

    let written = write(&work, set(&first, None, "b-an1", 1), None).await;
    write(&work, set(&first, None, "b-an2", 1), Some(written.version)).await;

    assert_eq!(board_order(&work).await.expect("order"), order);
    let head = work.head().await.expect("head");
    assert_eq!(head.thread_latest(&first.id).expect("latest"), latest);
    assert_eq!(head.node(&first.id).expect("card").uuid, first.uuid);
    assert!(
        head.sources_into(&first.id, hylla_work::WorkEdgeKind::On)
            .is_empty(),
        "no thread line"
    );
}

/// A handover's line is thread activity, as every comment is (DL-616 item 1):
/// the card it lands on rises to the top of its column. Nothing else moves: the
/// other cards keep their order, the card keeps its version, and a write on a
/// card nothing is handed out from stays silent however the queue is declared.
#[tokio::test]
async fn a_handover_line_raises_its_own_card_and_no_other() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let bottom = card(&work, "bottom").await;
    let middle = card(&work, "middle").await;
    let top = card(&work, "top").await;
    let shown = |order: &hylla_work::BoardOrder| order.columns["ready"].clone();
    assert_eq!(
        shown(&board_order(&work).await.expect("order")),
        [top.id.clone(), middle.id.clone(), bottom.id.clone()],
        "control: the latest activity first"
    );

    let parked = card_in(&work, "parked", "backlog").await;
    let before = board_order(&work).await.expect("order");
    let silent = write_live(&work, set(&parked, None, "b-an2", 1), None).await;
    assert!(silent.record.offer.is_none(), "{silent:?}");
    assert_eq!(board_order(&work).await.expect("order"), before);

    let handed = write_live(&work, set(&bottom, None, "b-an1", 1), None).await;
    assert!(handed.record.offer.is_some(), "{handed:?}");
    assert_eq!(
        shown(&board_order(&work).await.expect("order")),
        [bottom.id.clone(), top.id.clone(), middle.id.clone()],
        "its card rose; the others kept their order"
    );
    let head = work.head().await.expect("head");
    assert_eq!(head.node(&bottom.id).expect("card").uuid, bottom.uuid);
    assert_eq!(
        board_order(&work).await.expect("order").columns["backlog"],
        std::slice::from_ref(&parked.id),
        "another column is untouched"
    );
}

/// A write over a version replaced since is refused with what is there now, and
/// writes nothing; so is a first write over one that exists, and a write naming
/// a version where none was ever written.
#[tokio::test]
async fn a_stale_assignment_refuses() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "on").await;
    let refused = try_write(&work, set(&on, None, "b-an1", 1), Some(Uuid::new_v4())).await;
    assert!(
        matches!(refused, Err(AssignmentError::Stale { current: None })),
        "{refused:?}"
    );
    let first = write(&work, set(&on, None, "b-an1", 1), None).await;
    let second = write(&work, set(&on, None, "b-an2", 2), Some(first.version)).await;

    for base in [Some(first.version), None] {
        let refused = try_write(&work, set(&on, None, "b-an3", 3), base).await;
        match refused {
            Err(AssignmentError::Stale { current: Some(now) }) => assert_eq!(*now, second),
            other => panic!("{base:?}: {other:?}"),
        }
    }
    assert_eq!(
        work.assignment(&on.id, None).await.expect("read"),
        Some(second)
    );
}

/// Of two handles racing from one version, exactly one lands, whichever it is,
/// and what is stored is that one's.
#[tokio::test]
async fn two_assignees_racing_get_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let one = open(&dir).await;
    let other = open(&dir).await;
    let on = card(&one, "on").await;
    let first = write(&one, set(&on, None, "b-an1", 1), None).await;

    let (a, b) = tokio::join!(
        try_write(&one, set(&on, None, "racer-a", 2), Some(first.version)),
        try_write(&other, set(&on, None, "racer-b", 2), Some(first.version)),
    );
    let landed = match (a, b) {
        (Ok(won), Err(AssignmentError::Stale { .. }))
        | (Err(AssignmentError::Stale { .. }), Ok(won)) => won,
        other => panic!("exactly one lands: {other:?}"),
    };
    assert_eq!(
        one.assignment(&on.id, None).await.expect("read"),
        Some(landed)
    );

    let fresh = card(&one, "fresh").await;
    let (a, b) = tokio::join!(
        try_write(&one, set(&fresh, None, "racer-a", 1), None),
        try_write(&other, set(&fresh, None, "racer-b", 1), None),
    );
    assert!(
        matches!(
            (&a, &b),
            (Ok(_), Err(AssignmentError::Stale { .. }))
                | (Err(AssignmentError::Stale { .. }), Ok(_))
        ),
        "of two first writes, exactly one lands: {a:?} {b:?}"
    );
}

/// Duties on one card keep their own owner, assignee, rank, scope and version.
#[tokio::test]
async fn duties_on_one_card_stay_distinct() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "shared").await;
    let whole = write(&work, set(&on, None, "b-an1", 1), None).await;
    let a15 = write(&work, set(&on, Some("A15"), "b-an2", 2), None).await;
    let a17 = write(&work, set(&on, Some("A17"), "b-oai3", 3), None).await;

    let mut stored = work.assignments().await.expect("all");
    stored.sort_by_key(|a| a.record.rank);
    assert_eq!(stored, [whole, a15.clone(), a17.clone()]);
    assert_ne!(a15.id, a17.id);
    assert_eq!(a15.scope, "the whole scope of A15");
    assert_eq!(
        work.assignment(&on.id, Some("A17")).await.expect("read"),
        Some(a17)
    );
    assert_eq!(
        work.assignment(&on.id, Some("A99")).await.expect("read"),
        None
    );
}

/// A new handle, as after a restart, reads what an old one wrote, and goes on
/// from its version.
#[tokio::test]
async fn assignment_survives_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let written = {
        let work = open(&dir).await;
        let on = card(&work, "on").await;
        write(&work, set(&on, None, "b-an1", 7), None).await
    };
    let work = open(&dir).await;
    let on = written.record.card.clone();
    let read = work
        .assignment(&on, None)
        .await
        .expect("read")
        .expect("kept");
    assert_eq!(read, written);
    let on_card = work.head().await.expect("head").node(&on).expect("card");
    write(&work, set(&on_card, None, "b-an2", 8), Some(read.version)).await;
}

/// Each thing the queue cannot act on is refused by its own error, and nothing
/// is written.
#[tokio::test]
async fn what_the_queue_cannot_act_on_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "on").await;

    let undeclared = AssignmentSet {
        state: "whenever".to_owned(),
        ..set(&on, None, "b-an1", 1)
    };
    let refused = try_write(&work, undeclared, None).await;
    assert!(
        matches!(&refused, Err(AssignmentError::Work(WorkError::BadAssignment { reason }))
            if reason.contains("whenever")),
        "{refused:?}"
    );

    let comment = work
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "said".to_owned(),
                author: orch(),
                body: "said".to_owned(),
                to: Vec::new(),
            },
            &[(hylla_work::WorkEdgeKind::On, on.id.clone())],
        )
        .await
        .expect("comment");
    let prose_blocker = AssignmentSet {
        blocked_by: vec![comment.id.clone()],
        ..set(&on, None, "b-an1", 1)
    };
    let refused = try_write(&work, prose_blocker, None).await;
    assert!(
        matches!(
            &refused,
            Err(AssignmentError::Work(WorkError::BadAssignment { .. }))
        ),
        "{refused:?}"
    );

    let own_id = work
        .id_for(
            WorkNodeKind::Assignment,
            &format!(
                "{}.",
                on.id.as_str().replace('/', "%2F").replace('.', "%2E")
            ),
        )
        .expect("id");
    let itself = AssignmentSet {
        blocked_by: vec![own_id],
        ..set(&on, None, "b-an1", 1)
    };
    let refused = try_write(&work, itself, None).await;
    assert!(
        matches!(&refused, Err(AssignmentError::Work(WorkError::BadAssignment { reason }))
            if reason.contains("itself")),
        "{refused:?}"
    );

    let missing = AssignmentSet {
        card: work.id_for(WorkNodeKind::Card, "no-such-card").expect("id"),
        ..set(&on, None, "b-an1", 1)
    };
    assert!(try_write(&work, missing, None).await.is_err());
    assert_eq!(work.assignments().await.expect("all"), Vec::new());
}

/// A blocker's id may be a card, an assignment or a question, and reads back.
#[tokio::test]
async fn a_typed_blocker_reads_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let first = card(&work, "first").await;
    let later = card(&work, "later").await;
    let done_first = write(&work, set(&first, None, "b-an1", 1), None).await;
    let blocked = AssignmentSet {
        blocked_by: vec![first.id.clone(), done_first.id.clone()],
        ..set(&later, None, "b-an2", 2)
    };
    let written = write(&work, blocked, None).await;
    assert_eq!(
        written.record.blocked_by,
        [first.id.clone(), done_first.id.clone()]
    );
}

/// Deleting the card leaves its assignment naming a card no longer there, for
/// the queue's reads to report and the delete to name; the delete itself meets
/// no thread of it, and a board read and a search meet no assignment.
#[tokio::test]
async fn an_assignment_stays_out_of_board_reads_and_outlives_its_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "on").await;
    let written = write(&work, set(&on, None, "b-an1", 1), None).await;

    let found = hylla_work::search_board_as_declared(
        &work,
        None,
        None,
        serde_json::from_value(serde_json::json!({"query": "whole scope"})).expect("request"),
    )
    .await
    .expect("search");
    assert!(found.cards.is_empty(), "scope text is no card: {found:?}");

    let deleted = work.delete_card(&on).await.expect("delete");
    assert_eq!(
        deleted.nodes,
        std::slice::from_ref(&on.id),
        "only the card closes"
    );
    assert_eq!(
        deleted.assignments_left,
        std::slice::from_ref(&written.id),
        "the delete names it"
    );
    let left = work.assignments().await.expect("all");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].record.card, on.id);
}

/// A duty left on a deleted card can be closed, by a write over its version
/// that says it is finished, and that releases what waited on it. Any other
/// write stays refused: nothing can be handed out on a card that is gone.
#[tokio::test]
async fn a_duty_on_a_deleted_card_can_still_be_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "on").await;
    let waiting_on = card(&work, "waiting").await;
    let duty = write(
        &work,
        AssignmentSet {
            assignee: None,
            ..set(&on, None, "b-an1", 1)
        },
        None,
    )
    .await;
    let held = write(
        &work,
        AssignmentSet {
            blocked_by: vec![duty.id.clone()],
            ..set(&waiting_on, None, "b-an2", 1)
        },
        None,
    )
    .await;
    work.delete_card(&on).await.expect("delete");

    let still_open = AssignmentSet {
        assignee: None,
        ..set(&on, None, "b-an1", 1)
    };
    assert!(
        try_write(&work, still_open.clone(), Some(duty.version))
            .await
            .is_err(),
        "a gone card takes no more work"
    );
    let unwritten = AssignmentSet {
        state: state(QueueStateMeans::Finished),
        duty: Some("never-written".to_owned()),
        ..still_open.clone()
    };
    assert!(
        try_write(&work, unwritten, None).await.is_err(),
        "nothing to close"
    );

    let closed = write_live(
        &work,
        AssignmentSet {
            state: state(QueueStateMeans::Finished),
            ..still_open
        },
        Some(duty.version),
    )
    .await;
    assert_eq!(closed.record.state, state(QueueStateMeans::Finished));
    let then = work
        .assignment(&waiting_on.id, None)
        .await
        .expect("read")
        .expect("there");
    assert_eq!(then.id, held.id);
    assert!(then.record.offer.is_some(), "what waited on it is released");
}
