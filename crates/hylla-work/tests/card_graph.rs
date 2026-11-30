//! A card graph: the focus, its parent, its sub-cards, the cards it links
//! and that link it, and what its duties wait on, as one bounded read. A wait
//! is its own kind of edge; a card the reader may not see is counted, never
//! named.

use std::collections::BTreeSet;
use std::num::NonZeroU32;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{BoardNames, BoardQueue, QueueStateMeans, shipped_board_queue};
use hylla_work::{
    AssignmentSet, Author, CardEdge, CardEdgeKind, CardGraph, CardGraphBounds, CardGraphLeftOut,
    DeclaredColumns, NewCard, QueueRules, Reader, Sight, WorkGraph, WorkLimits, WorkNode,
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

fn queue() -> BoardQueue {
    let mut quiet = shipped_board_queue().expect("the shipped queue");
    quiet.triggers.clear();
    quiet
}

/// An agent that sees every column.
fn writer_sight() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::new())
}

/// An agent for whom `vault` is the person's alone.
fn agent() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::from(["vault".to_owned()]))
}

async fn card(
    work: &WorkGraph,
    key: &str,
    column: &str,
    related: &[NodeId],
    parent: Option<&NodeId>,
) -> WorkNode {
    work.create_card_referencing(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orchestrator").expect("author"),
            title: format!("Title of {key}"),
            column: column.to_owned(),
            body: format!("Body of {key}"),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["ready", "vault"]).expect("columns"),
        &limits(),
        Vec::new(),
        related,
        parent,
    )
    .await
    .expect("card")
}

async fn blocked_by(work: &WorkGraph, card: &WorkNode, blockers: Vec<NodeId>) {
    let (declared, sight, names) = (queue(), writer_sight(), BoardNames::default());
    let waiting = declared
        .states
        .iter()
        .find(|s| s.means == QueueStateMeans::Waiting)
        .expect("declared")
        .name
        .clone();
    work.assignment_set(
        AssignmentSet {
            card: card.id.clone(),
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: Some("b-an1".to_owned()),
            rank: Some(1),
            state: waiting,
            blocked_by: blockers,
            scope: "the scope".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        None,
        QueueRules {
            queue: &declared,
            sight: &sight,
            names: &names,
        },
        &["b-an1".to_owned()],
        &limits(),
    )
    .await
    .expect("assigned");
}

fn bounds(max_cards: u32) -> CardGraphBounds {
    CardGraphBounds {
        max_cards: NonZeroU32::new(max_cards).unwrap(),
    }
}

async fn graph(work: &WorkGraph, focus: &WorkNode, sight: &Sight, max_cards: u32) -> CardGraph {
    let at = work.high_water().await.expect("pin");
    work.card_graph_at(
        &focus.id,
        at,
        sight,
        &BoardNames::default(),
        &bounds(max_cards),
    )
    .await
    .expect("card graph")
    .expect("the focus is seen")
}

fn keys(graph: &CardGraph) -> Vec<&str> {
    graph.cards.iter().map(|c| c.key.as_str()).collect()
}

/// The plan sits under a goal and holds two steps; it links one card and is
/// linked by another; its duty waits on a blocker; and it links a card in a
/// column the agent may not see.
struct Fixture {
    goal: WorkNode,
    plan: WorkNode,
    first: WorkNode,
    second: WorkNode,
    linked: WorkNode,
    linking: WorkNode,
    blocker: WorkNode,
}

async fn fixture(work: &WorkGraph) -> Fixture {
    let goal = card(work, "goal", "ready", &[], None).await;
    let linked = card(work, "linked", "ready", &[], None).await;
    let hidden = card(work, "hidden", "vault", &[], None).await;
    let blocker = card(work, "blocker", "ready", &[], None).await;
    let plan = card(
        work,
        "plan",
        "ready",
        &[linked.id.clone(), hidden.id.clone()],
        Some(&goal.id),
    )
    .await;
    let first = card(work, "first", "ready", &[], Some(&plan.id)).await;
    let second = card(work, "second", "ready", &[], Some(&plan.id)).await;
    let linking = card(
        work,
        "linking",
        "ready",
        std::slice::from_ref(&plan.id),
        None,
    )
    .await;
    blocked_by(work, &plan, vec![blocker.id.clone()]).await;
    blocked_by(work, &second, vec![first.id.clone()]).await;
    Fixture {
        goal,
        plan,
        first,
        second,
        linked,
        linking,
        blocker,
    }
}

fn edge(from: &WorkNode, to: &WorkNode, kind: CardEdgeKind) -> CardEdge {
    CardEdge {
        from: from.id.clone(),
        to: to.id.clone(),
        kind,
    }
}

#[tokio::test]
async fn card_graph_holds_parent_sub_cards_links_both_ways_and_waits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let graph = graph(&work, &f.plan, &agent(), 50).await;

    assert_eq!(
        keys(&graph),
        [
            "plan", "goal", "first", "second", "linked", "linking", "blocker"
        ]
    );
    let mut expected = vec![
        edge(&f.plan, &f.goal, CardEdgeKind::Parent),
        edge(&f.first, &f.plan, CardEdgeKind::Parent),
        edge(&f.second, &f.plan, CardEdgeKind::Parent),
        edge(&f.plan, &f.linked, CardEdgeKind::Link),
        edge(&f.linking, &f.plan, CardEdgeKind::Link),
        edge(&f.plan, &f.blocker, CardEdgeKind::Wait),
        edge(&f.second, &f.first, CardEdgeKind::Wait),
    ];
    let mut actual = graph.edges.clone();
    let order = |e: &CardEdge| (e.kind, e.from.clone(), e.to.clone());
    expected.sort_by_key(order);
    actual.sort_by_key(order);
    assert_eq!(actual, expected);
    assert_eq!(
        graph.left_out,
        CardGraphLeftOut {
            out_of_sight: 1,
            ..CardGraphLeftOut::default()
        },
        "the vault card is counted, never named"
    );
}

/// A wait is its own kind, apart from the parent edge a sub-card has: the
/// second step waits on the first and still sits under the plan.
#[tokio::test]
async fn card_graph_a_wait_is_never_a_parent_or_a_link() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let graph = graph(&work, &f.second, &writer_sight(), 50).await;
    let between: Vec<CardEdgeKind> = graph
        .edges
        .iter()
        .filter(|e| e.from == f.second.id && e.to == f.first.id)
        .map(|e| e.kind)
        .collect();
    assert_eq!(between, [CardEdgeKind::Wait]);
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.from == f.second.id && e.to == f.plan.id && e.kind == CardEdgeKind::Parent)
    );
}

#[tokio::test]
async fn card_graph_counts_the_cards_past_its_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let graph = graph(&work, &f.plan, &agent(), 3).await;
    assert_eq!(keys(&graph), ["plan", "goal", "first"]);
    assert_eq!(
        graph.left_out.cards, 5,
        "second, linked, hidden, linking, blocker"
    );
    assert!(
        graph.edges.iter().all(|e| e.kind != CardEdgeKind::Wait),
        "the blocker is past the bound"
    );
    assert_eq!(graph.left_out.waits_elsewhere, 1);
}

#[tokio::test]
async fn card_graph_of_a_card_the_reader_may_not_see_is_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let hidden = card(&work, "hidden", "vault", &[], None).await;
    let at = work.high_water().await.expect("pin");
    let read = work
        .card_graph_at(
            &hidden.id,
            at,
            &agent(),
            &BoardNames::default(),
            &bounds(50),
        )
        .await
        .expect("card graph");
    assert_eq!(read, None);
}
