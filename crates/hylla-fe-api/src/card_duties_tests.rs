//! The person's card read carries the card's duties, as the core reads them.
//! Who may not see a card is the core's test: the person sees every column.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{BoardNames, QueueStateMeans, SettingsDb, shipped_board_queue};
use hylla_work::{
    AssignmentSet, Author, DeclaredColumns, NewCard, QueueRules, Reader, Sight, WorkGraph,
    WorkLimits, WorkNode,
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
