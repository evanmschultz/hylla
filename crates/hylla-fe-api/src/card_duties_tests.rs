//! The person's card read carries the card's duties, as the core reads them.
//! Who may not see a card is the core's test: the person sees every column.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
use hylla_settings::{
    BoardNames, QueueStateMeans, SettingsDb, shipped_board_queue, shipped_board_settled,
};
use hylla_work::{
    AssignmentSet, Author, BoardColumns, DeclaredColumns, NewCard, QueueRules, Reader, Sight,
    WorkGraph, WorkLimits, WorkNode,
};
use pretty_assertions::assert_eq;

use super::kanban_card_now;
use crate::dto::KanbanCardDuty;

const COLUMNS: [&str; 2] = ["ready", "running"];

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn board(dir: &tempfile::TempDir) -> (WorkGraph, SettingsDb) {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for (at, column) in (1000..).step_by(10).zip(COLUMNS) {
        settings
            .vocab_column_declare(column, at)
            .await
            .expect("column");
    }
    (work, settings)
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: format!("Title of {key}"),
            column: "ready".to_owned(),
            body: format!("Body of {key}"),
            to: Vec::new(),
        },
        &DeclaredColumns::new(COLUMNS).expect("columns"),
    )
    .await
    .expect("card")
}

/// The name of the queue state that means `means`.
fn state(means: QueueStateMeans) -> String {
    shipped_board_queue()
        .expect("the shipped queue")
        .states
        .into_iter()
        .find(|s| s.means == means)
        .expect("declared")
        .name
}

/// Set a duty, read the card, see the duty. A card with no duty reads an
/// empty list; a card that is not there reads none.
#[tokio::test]
async fn card_duties_the_persons_card_read_returns_them() {
    let dir = tempfile::tempdir().expect("dir");
    let (work, settings) = board(&dir).await;
    let on = card(&work, "on").await;
    let blocker = card(&work, "first").await;
    let read = kanban_card_now(&work, &settings, on.id.as_str())
        .await
        .expect("read");
    assert!(read.free_card.is_some(), "control: the card reads");
    assert_eq!(read.duties, Some(Vec::new()), "no duty yet");

    // The shipped queue with no event, so the write lands the row alone.
    let mut queue = shipped_board_queue().expect("the shipped queue");
    queue.triggers.clear();
    let sight = Sight::new(Reader::Agent, BTreeSet::new());
    let names = BoardNames::default();
    let columns = BoardColumns::new(COLUMNS, &BTreeSet::new());
    let settled = shipped_board_settled().expect("the seed");
    work.assignment_set(
        AssignmentSet {
            card: on.id.clone(),
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: Some("b-an1".to_owned()),
            rank: Some(1),
            state: state(QueueStateMeans::Waiting),
            blocked_by: vec![blocker.id.clone()],
            scope: "the scope".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        None,
        QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        },
        &["b-an1".to_owned()],
        &WorkLimits::resolve(&cascade()).expect("limits"),
    )
    .await
    .expect("assigned");

    let read = kanban_card_now(&work, &settings, on.id.as_str())
        .await
        .expect("read");
    assert_eq!(
        read.duties,
        Some(vec![KanbanCardDuty {
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: Some("b-an1".to_owned()),
            state: state(QueueStateMeans::Waiting),
            blocked_by: vec![blocker.id.as_str().to_owned()],
            blocked_out_of_sight: 0,
            holder_ended: None,
        }])
    );
    let other = kanban_card_now(&work, &settings, blocker.id.as_str())
        .await
        .expect("read");
    assert_eq!(other.duties, Some(Vec::new()), "only its own card's");
    assert_eq!(read.duties_unreadable, None, "every row reads");

    let gone = kanban_card_now(&work, &settings, "hylla.work@main/card/k-ghost")
        .await
        .expect("read");
    assert!(
        gone.card.is_none() && gone.free_card.is_none(),
        "control: no card"
    );
    assert_eq!(gone.duties, None, "no card, no duty read");
}

/// A duty row on a card the person sees that no build can read is left out
/// of the card's duties and counted.
#[tokio::test]
async fn card_duties_a_duty_row_that_cannot_be_read_is_counted() {
    let dir = tempfile::tempdir().expect("dir");
    let (work, settings) = board(&dir).await;
    let on = card(&work, "on").await;
    let mut queue = shipped_board_queue().expect("the shipped queue");
    queue.triggers.clear();
    let sight = Sight::new(Reader::Agent, BTreeSet::new());
    let names = BoardNames::default();
    let columns = BoardColumns::new(COLUMNS, &BTreeSet::new());
    let settled = shipped_board_settled().expect("the seed");
    let set = |duty: &str| AssignmentSet {
        card: on.id.clone(),
        duty: Some(duty.to_owned()),
        owner: Some("orch".to_owned()),
        assignee: Some("b-an1".to_owned()),
        rank: Some(1),
        state: state(QueueStateMeans::Waiting),
        blocked_by: Vec::new(),
        scope: "the scope".to_owned(),
        author: Author::new("orch").expect("author"),
    };
    let rules = QueueRules {
        queue: &queue,
        sight: &sight,
        names: &names,
        columns: &columns,
        settled: &settled,
    };
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let mut rows = Vec::new();
    for duty in ["ship", "check"] {
        rows.push(
            work.assignment_set(set(duty), None, rules, &["b-an1".to_owned()], &limits)
                .await
                .expect("assigned"),
        );
    }
    let read = kanban_card_now(&work, &settings, on.id.as_str())
        .await
        .expect("read");
    assert_eq!(read.duties_unreadable, None, "control: every row reads");

    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    let mut row = work
        .storage()
        .get_node(&scope, &rows[1].id)
        .await
        .expect("row");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    row.core.content = Some("not a duty".to_owned());
    row.version = SnapshotWindow::open(at);
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("broken row");

    let read = kanban_card_now(&work, &settings, on.id.as_str())
        .await
        .expect("a duty row that cannot be read does not fail the read");
    assert_eq!(read.duties_unreadable, Some(1), "counted");
    let duties = read.duties.expect("duties");
    assert_eq!(duties.len(), 1, "{duties:?}");
    assert_eq!(duties[0].duty.as_deref(), Some("ship"));
}
