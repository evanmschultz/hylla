//! A card graph: the focus, its parent, its sub-cards, the cards it links
//! and that link it, and what its duties wait on, as one bounded read. A wait
//! is its own kind of edge; a card the reader may not see is counted, never
//! named.
//!
//! A board graph: every card of the board the reader may see and the same
//! edges between them, in a number of store reads the board's size does not
//! change.

use std::collections::{BTreeSet, HashMap};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use futures::{StreamExt, TryStreamExt};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier, Cursor, DriftFinding, Edge, EdgeFamily,
    EdgeQuery, Node, NodeId, NodeIdBuilder, NodeQuery, Page, Scope, SearchHit, SearchQuery,
    Snapshot, SnapshotWindow,
};
use hylla_settings::{
    BoardNames, BoardQueue, QueueStateMeans, shipped_board_queue, shipped_board_settled,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, Storage, StorageError, VectorIndex, WorkCardFacts,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{
    Assignment, AssignmentSet, Author, BoardColumns, BoardGraph, BoardGraphBounds, CardEdge,
    CardEdgeKind, CardGraph, CardGraphBounds, CardGraphLeftOut, DeclaredColumns, EntryMeta,
    NewCard, NewWorkNode, QueueRules, Reader, Sight, WaitsOnFocus, WorkEdgeKind, WorkGraph,
    WorkLimits, WorkNode, WorkNodeKind,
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

// Box repeated fixture calls so their unoptimized callers do not reserve
// stack space for a full write future at every await site.
fn card(
    work: &WorkGraph,
    key: &str,
    column: &str,
    related: &[NodeId],
    parent: Option<&NodeId>,
) -> impl Future<Output = WorkNode> {
    Box::pin(async move {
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
    })
}

async fn blocked_by(work: &WorkGraph, card: &WorkNode, blockers: Vec<NodeId>) {
    duty(work, card, None, blockers).await;
}

/// Writes `duty` on `card`, waiting on `blockers`.
async fn duty(
    work: &WorkGraph,
    card: &WorkNode,
    duty: Option<&str>,
    blockers: Vec<NodeId>,
) -> Assignment {
    let (declared, sight, names) = (queue(), writer_sight(), BoardNames::default());
    let columns = BoardColumns::new(["ready", "vault"], &BTreeSet::new());
    let settled = shipped_board_settled().expect("the seed");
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
            duty: duty.map(str::to_owned),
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
            columns: &columns,
            settled: &settled,
        },
        &["b-an1".to_owned()],
        &limits(),
    )
    .await
    .expect("assigned")
}

fn bounds(max_cards: u32) -> CardGraphBounds {
    CardGraphBounds {
        max_cards: NonZeroU32::new(max_cards).unwrap(),
        max_ties: NonZeroU32::new(1_000).unwrap(),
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
        entry: None,
        count: 1,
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
            not_shown: 1,
            ..CardGraphLeftOut::default()
        },
        "the vault card is counted, never named"
    );
    assert_eq!(graph.waits_on_focus, WaitsOnFocus::NotRead);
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
        graph.left_out.cards, 4,
        "second, linked, linking, blocker; the vault card is not shown, not cut"
    );
    assert_eq!(graph.left_out.not_shown, 1);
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

/// A board in memory, with the store kept to count the rows a read takes.
async fn memory() -> (SqliteStorage, WorkGraph) {
    let store = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
        .await
        .expect("store");
    let work = WorkGraph::from_storage(Arc::new(store.clone()))
        .await
        .expect("work graph");
    (store, work)
}

/// The rows the plan's graph reads at a pin older than the board's last
/// write, on a board that holds `filler` more cards with a duty each.
async fn rows_read_at_a_past_pin(filler: usize) -> (u64, u64) {
    let (store, work) = memory().await;
    let f = fixture(&work).await;
    for n in 0..filler {
        let other = card(&work, &format!("other-{n}"), "ready", &[], None).await;
        blocked_by(&work, &other, vec![f.goal.id.clone()]).await;
    }
    let at = work.high_water().await.expect("pin");
    card(&work, "after-the-pin", "ready", &[], None).await;
    let (rows, steps) = (
        store.reader_payload_row_count(),
        store.reader_vm_step_count(),
    );
    work.card_graph_at(
        &f.plan.id,
        at,
        &agent(),
        &BoardNames::default(),
        &bounds(50),
    )
    .await
    .expect("card graph")
    .expect("seen");
    (
        store.reader_payload_row_count() - rows,
        store.reader_vm_step_count() - steps,
    )
}

#[tokio::test]
async fn card_graph_at_a_past_pin_reads_rows_by_the_shown_cards_not_the_board() {
    let small = rows_read_at_a_past_pin(2).await;
    let large = rows_read_at_a_past_pin(40).await;
    assert_eq!(
        small.0, large.0,
        "payload rows read, then (rows, steps) on 2 and 40 more cards: {small:?} {large:?}"
    );
    assert!(
        large.1 < small.1 * 2,
        "steps grow with the board: (rows, steps) {small:?} {large:?}"
    );
}

/// A duty on the plan that waits on the plan's other duty draws nothing and
/// is no wait elsewhere.
#[tokio::test]
async fn card_graph_a_wait_on_its_own_card_is_no_edge_and_no_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let first = duty(&work, &f.plan, Some("ship"), vec![]).await;
    duty(&work, &f.plan, Some("check"), vec![first.id.clone()]).await;
    let graph = graph(&work, &f.plan, &agent(), 50).await;
    assert_eq!(graph.left_out.waits_elsewhere, 0, "{:?}", graph.left_out);
    assert!(graph.edges.iter().all(|e| e.from != e.to));
}

/// Whatever `max_cards` is, the hidden card is counted the same, takes no
/// place, and the cards shown are the same list cut shorter.
#[tokio::test]
async fn card_graph_max_cards_tells_nothing_of_a_hidden_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let whole = graph(&work, &f.plan, &agent(), 50).await;
    for max in 1..=8 {
        let cut = graph(&work, &f.plan, &agent(), max).await;
        assert_eq!(cut.left_out.not_shown, 1, "max_cards {max}");
        let shown = keys(&cut);
        assert!(!shown.contains(&"hidden"));
        assert_eq!(shown, keys(&whole)[..shown.len()], "max_cards {max}");
        assert_eq!(
            shown.len() + cut.left_out.cards,
            whole.cards.len(),
            "max_cards {max}"
        );
    }
}

/// A comment that links the plan puts its card in the plan's graph, linked;
/// a comment on the plan that links the plan draws nothing.
#[tokio::test]
async fn card_graph_a_link_from_an_entry_is_its_cards_and_a_self_link_is_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let before = graph(&work, &f.plan, &agent(), 50).await;
    let comment = |key: &str| NewWorkNode {
        kind: WorkNodeKind::Comment,
        key: key.into(),
        author: Author::new("orchestrator").expect("author"),
        body: format!("{key} links the plan"),
        to: Vec::new(),
    };
    work.create_entry(
        comment("self-note"),
        &[
            (WorkEdgeKind::On, f.plan.id.clone()),
            (WorkEdgeKind::RefersTo, f.plan.id.clone()),
        ],
        EntryMeta::default(),
    )
    .await
    .expect("comment on the plan");
    let unchanged = graph(&work, &f.plan, &agent(), 50).await;
    assert_eq!(unchanged.cards, before.cards);
    assert_eq!(unchanged.edges, before.edges);
    assert_eq!(
        unchanged.left_out, before.left_out,
        "a self link counts nowhere"
    );

    let talker = card(&work, "talker", "ready", &[], None).await;
    work.create_entry(
        comment("talker-note"),
        &[
            (WorkEdgeKind::On, talker.id.clone()),
            (WorkEdgeKind::RefersTo, f.plan.id.clone()),
        ],
        EntryMeta::default(),
    )
    .await
    .expect("comment");
    let graph = graph(&work, &f.plan, &agent(), 50).await;
    assert!(keys(&graph).contains(&"talker"), "{:?}", keys(&graph));
    assert!(
        graph
            .edges
            .contains(&edge(&talker, &f.plan, CardEdgeKind::Link)),
        "{:?}",
        graph.edges
    );
}

/// An id that holds no card is counted with the hidden card, as one count.
#[tokio::test]
async fn card_graph_counts_a_gone_card_and_a_hidden_one_as_one() {
    let (store, work) = memory().await;
    let f = fixture(&work).await;
    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let gone = NodeIdBuilder::new(&artifact)
        .segment("card")
        .segment("never-made")
        .build();
    assert_eq!(
        gone.as_str().rsplit_once('/').map(|(base, _)| base),
        f.plan.id.as_str().rsplit_once('/').map(|(base, _)| base),
        "the id of a card"
    );
    let next = work.high_water().await.expect("pin").value() + 1;
    let scope = Scope::Artifact(artifact);
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![Edge {
                from: f.plan.id.clone(),
                to: gone,
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(WorkEdgeKind::RefersTo.as_str().into()),
                scope,
                algo_provenance: "card-graph-fixture@0".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(Snapshot::committed(next).expect("pin")),
            }],
        })
        .await
        .expect("a link to no card");
    let graph = graph(&work, &f.plan, &agent(), 50).await;
    assert_eq!(graph.left_out.not_shown, 2, "{:?}", graph.left_out);
    assert_eq!(graph.cards.len(), 7);
}

/// A link out of a shown card to something that is neither a card nor an
/// entry on one draws nothing and is counted, as one out of the focus is.
#[tokio::test]
async fn card_graph_counts_a_shown_cards_link_to_no_card() {
    let (store, work) = memory().await;
    let f = fixture(&work).await;
    let before = graph(&work, &f.plan, &agent(), 50).await;
    let artifact = work_artifact();
    let thing = NodeIdBuilder::new(&artifact)
        .segment("thing")
        .segment("not-a-card")
        .build();
    assert_eq!(
        WorkNodeKind::of_id(&thing),
        None,
        "neither a card nor an entry"
    );
    let scope = Scope::Artifact(artifact);
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![Edge {
                from: f.linked.id.clone(),
                to: thing,
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(WorkEdgeKind::RefersTo.as_str().into()),
                scope,
                algo_provenance: "card-graph-fixture@0".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(next_pin(&work).await),
            }],
        })
        .await
        .expect("a link to no card");
    let graph = graph(&work, &f.plan, &agent(), 50).await;
    assert_eq!(graph.cards, before.cards);
    assert_eq!(graph.edges, before.edges);
    assert_eq!(
        graph.left_out,
        CardGraphLeftOut {
            links_elsewhere: before.left_out.links_elsewhere + 1,
            ..before.left_out.clone()
        }
    );
}

/// A graph at an older pin shows the board as it was then.
#[tokio::test]
async fn card_graph_at_a_past_pin_shows_the_board_then() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let then = work.high_water().await.expect("pin");
    card(
        &work,
        "late",
        "ready",
        std::slice::from_ref(&f.plan.id),
        None,
    )
    .await;
    let now = graph(&work, &f.plan, &agent(), 50).await;
    assert!(keys(&now).contains(&"late"));
    let past = work
        .card_graph_at(
            &f.plan.id,
            then,
            &agent(),
            &BoardNames::default(),
            &bounds(50),
        )
        .await
        .expect("card graph")
        .expect("seen");
    assert_eq!(
        keys(&past),
        [
            "plan", "goal", "first", "second", "linked", "linking", "blocker"
        ]
    );
}

/// The tie reads stop at `max_ties` and say so.
#[tokio::test]
async fn card_graph_tie_reads_stop_at_their_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let tight = CardGraphBounds {
        max_ties: NonZeroU32::new(2).unwrap(),
        ..bounds(50)
    };
    let graph = work
        .card_graph_at(
            &f.plan.id,
            work.high_water().await.expect("pin"),
            &agent(),
            &BoardNames::default(),
            &tight,
        )
        .await
        .expect("card graph")
        .expect("seen");
    assert!(graph.left_out.ties_unread);
    let ties = graph
        .edges
        .iter()
        .filter(|e| e.kind != CardEdgeKind::Wait)
        .count();
    assert!(
        ties <= 2 + 2,
        "two around the focus, two among the rest: {ties}"
    );
    assert!(keys(&graph).contains(&"blocker"), "a wait is no tie");
}

fn comment(key: &str) -> NewWorkNode {
    NewWorkNode {
        kind: WorkNodeKind::Comment,
        key: key.into(),
        author: Author::new("orchestrator").expect("author"),
        body: format!("{key} links a card"),
        to: Vec::new(),
    }
}

fn work_artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

/// The pin of the next write.
async fn next_pin(work: &WorkGraph) -> Snapshot {
    Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
        .expect("pin")
}

/// An assignment's key as the board writes it.
fn duty_key(card: &NodeId, duty: Option<&str>) -> String {
    let part = |raw: &str| {
        raw.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    format!(
        "{}.{}",
        part(card.as_str()),
        duty.map_or(String::new(), part)
    )
}

/// `duty` on `card` as a build older than the duty's edge to its card wrote
/// it, opened at `at`: the row alone, copied from `template`, with no
/// `duty_of` edge.
fn duty_row(
    template: &Node,
    card: &NodeId,
    duty: Option<&str>,
    blockers: &[NodeId],
    serial: usize,
    at: Snapshot,
) -> Node {
    let mut row = template.clone();
    let key = duty_key(card, duty);
    row.core.id = NodeIdBuilder::new(&work_artifact())
        .segment("assignment")
        .segment(key.clone())
        .build();
    row.core.name = key.into();
    row.version = SnapshotWindow::open(at);
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("template")).expect("json");
    payload["uuid"] = serde_json::json!(format!("00000000-0000-4000-8000-{serial:012x}"));
    let record = &mut payload["assignment"];
    record["card"] = serde_json::json!(card.as_str());
    match duty {
        Some(duty) => record["duty"] = serde_json::json!(duty),
        None => {
            record.as_object_mut().expect("a record").remove("duty");
        }
    }
    record["blocked_by"] =
        serde_json::json!(blockers.iter().map(NodeId::as_str).collect::<Vec<_>>());
    row.core.content = Some(payload.to_string());
    row
}

/// Writes `duty` on `card` as a build older than the duty's edge to its card
/// wrote it: the row alone, copied from `template`, with no `duty_of` edge.
async fn duty_with_no_edge(
    work: &WorkGraph,
    template: &NodeId,
    card: &WorkNode,
    duty: Option<&str>,
    blockers: &[NodeId],
    serial: usize,
) {
    let scope = Scope::Artifact(work_artifact());
    let template = work
        .storage()
        .get_node(&scope, template)
        .await
        .expect("template duty");
    let row = duty_row(
        &template,
        &card.id,
        duty,
        blockers,
        serial,
        next_pin(work).await,
    );
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("a duty with no edge");
}

/// A duty written with no edge to its card, on the focus and on a shown card,
/// still draws its wait: the graph finds a card's duties by their ids, at the
/// board's last write and at an older pin.
#[tokio::test]
async fn card_graph_finds_the_waits_of_a_duty_with_no_edge_to_its_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let template = work
        .assignment(&f.plan.id, None)
        .await
        .expect("read")
        .expect("the plan's duty")
        .id;
    duty_with_no_edge(
        &work,
        &template,
        &f.plan,
        Some("legacy"),
        std::slice::from_ref(&f.first.id),
        1,
    )
    .await;
    duty_with_no_edge(
        &work,
        &template,
        &f.linked,
        None,
        std::slice::from_ref(&f.goal.id),
        2,
    )
    .await;
    let then = work.high_water().await.expect("pin");
    card(&work, "after-the-pin", "ready", &[], None).await;

    let now = graph(&work, &f.plan, &agent(), 50).await;
    let past = work
        .card_graph_at(
            &f.plan.id,
            then,
            &agent(),
            &BoardNames::default(),
            &bounds(50),
        )
        .await
        .expect("card graph")
        .expect("seen");
    for read in [&now, &past] {
        assert!(
            read.edges
                .contains(&edge(&f.plan, &f.first, CardEdgeKind::Wait)),
            "the focus's duty with no edge: {:?}",
            read.edges
        );
        assert!(
            read.edges
                .contains(&edge(&f.linked, &f.goal, CardEdgeKind::Wait)),
            "a shown card's duty with no edge: {:?}",
            read.edges
        );
    }
}

/// A comment on the focus that links a card draws a link from the focus, and
/// a comment on a shown card that links another shown card draws a link
/// between them.
#[tokio::test]
async fn card_graph_a_link_made_by_an_entry_on_a_card_is_that_cards() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let outside = card(&work, "outside", "ready", &[], None).await;
    work.create_entry(
        comment("plan-note"),
        &[
            (WorkEdgeKind::On, f.plan.id.clone()),
            (WorkEdgeKind::RefersTo, outside.id.clone()),
        ],
        EntryMeta::default(),
    )
    .await
    .expect("a comment on the plan");
    work.create_entry(
        comment("first-note"),
        &[
            (WorkEdgeKind::On, f.first.id.clone()),
            (WorkEdgeKind::RefersTo, f.linked.id.clone()),
        ],
        EntryMeta::default(),
    )
    .await
    .expect("a comment on the first step");
    let graph = graph(&work, &f.plan, &agent(), 50).await;
    assert!(keys(&graph).contains(&"outside"), "{:?}", keys(&graph));
    assert!(
        graph
            .edges
            .contains(&edge(&f.plan, &outside, CardEdgeKind::Link)),
        "{:?}",
        graph.edges
    );
    assert!(
        graph
            .edges
            .contains(&edge(&f.first, &f.linked, CardEdgeKind::Link)),
        "{:?}",
        graph.edges
    );
}

/// A tie read that ends exactly at `max_ties` is whole: the plan has three
/// ties out and three in, and the shown cards three among them.
#[tokio::test]
async fn card_graph_a_tie_read_that_ends_exactly_at_its_bound_is_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let exact = CardGraphBounds {
        max_ties: NonZeroU32::new(6).unwrap(),
        ..bounds(50)
    };
    let graph = work
        .card_graph_at(
            &f.plan.id,
            work.high_water().await.expect("pin"),
            &agent(),
            &BoardNames::default(),
            &exact,
        )
        .await
        .expect("card graph")
        .expect("seen");
    assert!(!graph.left_out.ties_unread, "{:?}", graph.left_out);
    assert_eq!(graph.cards.len(), 7);
}

/// A card row that cannot be read, on a card the focus links, fails nothing
/// and shows nothing of it: it is one more id not shown.
#[tokio::test]
async fn card_graph_a_card_row_that_cannot_be_read_is_counted_not_shown() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let scope = Scope::Artifact(work_artifact());
    let mut row = work
        .storage()
        .get_node(&scope, &f.linked.id)
        .await
        .expect("row");
    row.core.content = Some("not a card".to_owned());
    row.version = SnapshotWindow::open(next_pin(&work).await);
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("broken row");
    let graph = graph(&work, &f.plan, &agent(), 50).await;
    assert!(!keys(&graph).contains(&"linked"));
    assert_eq!(graph.left_out.not_shown, 2, "{:?}", graph.left_out);
    let shown = format!("{graph:?}");
    assert!(!shown.contains(f.linked.id.as_str()), "{shown}");
    assert!(!shown.contains("not a card"), "{shown}");
}

/// Writes a comment on `card` that links `to`, or links nothing.
async fn note_on(work: &WorkGraph, key: &str, card: &WorkNode, to: Option<&NodeId>) -> WorkNode {
    let mut links = vec![(WorkEdgeKind::On, card.id.clone())];
    links.extend(to.map(|to| (WorkEdgeKind::RefersTo, to.clone())));
    work.create_entry(comment(key), &links, EntryMeta::default())
        .await
        .expect("a comment")
}

/// A comment on another card that links a comment on the focus is a link to
/// the focus, and so is a card whose own text links it: each is one edge, and
/// it names the focus's comment. One on a card the reader may not see is
/// counted, never named.
#[tokio::test]
async fn card_graph_a_link_to_a_comment_on_the_focus_is_a_link_to_the_focus() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let note = note_on(&work, "plan-note", &f.plan, None).await;
    let talker = card(&work, "talker", "ready", &[], None).await;
    let secret = card(&work, "secret", "vault", &[], None).await;
    note_on(&work, "talker-note", &talker, Some(&note.id)).await;
    let linker = card(
        &work,
        "linker",
        "ready",
        std::slice::from_ref(&note.id),
        None,
    )
    .await;
    let before = graph(&work, &f.plan, &agent(), 50).await;
    note_on(&work, "secret-note", &secret, Some(&note.id)).await;
    let graph = graph(&work, &f.plan, &agent(), 50).await;

    for (linking, key) in [(&talker, "talker"), (&linker, "linker")] {
        assert!(keys(&graph).contains(&key), "{:?}", keys(&graph));
        let out: Vec<&CardEdge> = graph
            .edges
            .iter()
            .filter(|e| e.from == linking.id)
            .collect();
        assert_eq!(
            out,
            vec![&CardEdge {
                entry: Some(note.id.clone()),
                ..edge(linking, &f.plan, CardEdgeKind::Link)
            }],
            "one link, one edge, naming the comment"
        );
    }
    assert!(!keys(&graph).contains(&"secret"), "{:?}", keys(&graph));
    assert_eq!(
        graph.left_out.not_shown,
        before.left_out.not_shown + 1,
        "{:?}",
        graph.left_out
    );
    let shown = format!("{graph:?}");
    assert!(!shown.contains(secret.id.as_str()), "{shown}");
    assert!(!graph.left_out.ties_unread, "{:?}", graph.left_out);
}

/// Several links between two cards are one edge that counts them, either
/// way round the focus: the focus's text and two of its comments that link a
/// card, and a card's text and two of its comments that link the focus, each
/// give count 3, though the read around the focus and the read out of the
/// shown cards both take the rows into the focus. One link gives count 1.
#[tokio::test]
async fn card_graph_counts_the_links_behind_each_edge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let out = card(&work, "out", "ready", &[], None).await;
    let focus = card(&work, "focus", "ready", std::slice::from_ref(&out.id), None).await;
    note_on(&work, "focus-note", &focus, Some(&out.id)).await;
    note_on(&work, "focus-other-note", &focus, Some(&out.id)).await;
    let into = card(
        &work,
        "into",
        "ready",
        std::slice::from_ref(&focus.id),
        None,
    )
    .await;
    note_on(&work, "into-note", &into, Some(&focus.id)).await;
    note_on(&work, "into-other-note", &into, Some(&focus.id)).await;
    let once = card(
        &work,
        "once",
        "ready",
        std::slice::from_ref(&focus.id),
        None,
    )
    .await;
    let graph = graph(&work, &focus, &agent(), 50).await;

    let mut expected = vec![
        CardEdge {
            count: 3,
            ..edge(&focus, &out, CardEdgeKind::Link)
        },
        CardEdge {
            count: 3,
            ..edge(&into, &focus, CardEdgeKind::Link)
        },
        edge(&once, &focus, CardEdgeKind::Link),
    ];
    let mut actual = graph.edges.clone();
    let order = |e: &CardEdge| (e.kind, e.from.clone(), e.to.clone());
    expected.sort_by_key(order);
    actual.sort_by_key(order);
    assert_eq!(actual, expected);
}

/// The links into the focus's comments are read out of `max_ties` with the
/// rest: the plan's six ties, its comment's `on` row and two links into the
/// comment fill nine rows exactly, and one row fewer leaves a link unread.
#[tokio::test]
async fn card_graph_links_into_the_focus_comments_keep_to_the_tie_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let f = fixture(&work).await;
    let note = note_on(&work, "plan-note", &f.plan, None).await;
    let talker = card(&work, "talker", "ready", &[], None).await;
    let other = card(&work, "other", "ready", &[], None).await;
    note_on(&work, "talker-note", &talker, Some(&note.id)).await;
    note_on(&work, "other-note", &other, Some(&note.id)).await;
    let at = work.high_water().await.expect("pin");
    let read = |ties: u32| {
        let work = &work;
        let focus = f.plan.id.clone();
        async move {
            work.card_graph_at(
                &focus,
                at,
                &agent(),
                &BoardNames::default(),
                &CardGraphBounds {
                    max_ties: NonZeroU32::new(ties).unwrap(),
                    ..bounds(50)
                },
            )
            .await
            .expect("card graph")
            .expect("seen")
        }
    };

    let exact = read(9).await;
    assert!(!exact.left_out.ties_unread, "{:?}", exact.left_out);
    assert!(keys(&exact).contains(&"talker"), "{:?}", keys(&exact));
    assert!(keys(&exact).contains(&"other"), "{:?}", keys(&exact));

    let short = read(8).await;
    assert!(short.left_out.ties_unread, "{:?}", short.left_out);
    let linkers = keys(&short)
        .into_iter()
        .filter(|key| ["talker", "other"].contains(key))
        .count();
    assert_eq!(linkers, 1, "{:?}", keys(&short));
}

fn board_bounds(max_cards: u32, max_ties: u32, include_archived: bool) -> BoardGraphBounds {
    BoardGraphBounds {
        max_cards: NonZeroU32::new(max_cards).unwrap(),
        max_ties: NonZeroU32::new(max_ties).unwrap(),
        include_archived,
    }
}

async fn board(work: &WorkGraph, sight: &Sight, bounds: &BoardGraphBounds) -> BoardGraph {
    let at = work.high_water().await.expect("pin");
    work.board_graph_at(at, sight, &BoardNames::default(), bounds)
        .await
        .expect("board graph")
}

fn board_keys(graph: &BoardGraph) -> Vec<&str> {
    graph.cards.iter().map(|c| c.key.as_str()).collect()
}

/// Each edge as its two cards' keys, its kind and its count, in the graph's
/// order.
fn board_edges(graph: &BoardGraph) -> Vec<(&str, &str, CardEdgeKind, usize)> {
    let keys: HashMap<&NodeId, &str> = graph
        .cards
        .iter()
        .map(|c| (&c.id, c.key.as_str()))
        .collect();
    graph
        .edges
        .iter()
        .map(|e| (keys[&e.from], keys[&e.to], e.kind, e.count))
        .collect()
}

/// What a case's board holds.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Empty,
    NoTies,
    Parents,
    LinksBothWays,
    DuplicateLink,
    ThreeLinks,
    LinkCycle,
    WaitInside,
    WaitOnADuty,
    WaitOnAnotherBoard,
    WaitOnNoCard,
    PrivateWithTies,
    Archived,
    ArchivedParent,
    Chain,
    ParentsAndLinks,
}

/// A card id on a board of another branch. A blocker must name a card, a
/// duty or a question of this board, so a duty row that names this is one no
/// write makes, and it reads as a row that cannot be read.
fn card_on_another_board() -> NodeId {
    NodeIdBuilder::new(&ArtifactRef::new("hylla.work", "other").expect("artifact"))
        .segment("card")
        .segment("away")
        .build()
}

/// A card id of this board that holds no card.
fn no_card() -> NodeId {
    NodeIdBuilder::new(&work_artifact())
        .segment("card")
        .segment("never-made")
        .build()
}

/// Writes on `a` a duty with no edge, waiting on `on`, from a template duty
/// that waits on nothing.
async fn waits_on(work: &WorkGraph, a: &WorkNode, on: NodeId) {
    let template = duty(work, a, Some("template"), vec![]).await;
    duty_with_no_edge(work, &template.id, a, Some("away"), &[on], 1).await;
}

async fn seed(work: &WorkGraph, shape: Shape) {
    let ready = |key: &'static str| card(work, key, "ready", &[], None);
    match shape {
        Shape::Empty => {}
        Shape::NoTies => {
            ready("a").await;
            ready("b").await;
        }
        Shape::Parents => {
            let goal = ready("goal").await;
            let plan = card(work, "plan", "ready", &[], Some(&goal.id)).await;
            card(work, "first", "ready", &[], Some(&plan.id)).await;
            card(work, "second", "ready", &[], Some(&plan.id)).await;
        }
        Shape::LinksBothWays => {
            let a = ready("a").await;
            let b = card(work, "b", "ready", std::slice::from_ref(&a.id), None).await;
            note_on(work, "a-note", &a, Some(&b.id)).await;
        }
        Shape::DuplicateLink => {
            let a = ready("a").await;
            let b = card(work, "b", "ready", std::slice::from_ref(&a.id), None).await;
            note_on(work, "b-note", &b, Some(&a.id)).await;
        }
        Shape::ThreeLinks => {
            let a = ready("a").await;
            let b = card(work, "b", "ready", std::slice::from_ref(&a.id), None).await;
            note_on(work, "b-note", &b, Some(&a.id)).await;
            note_on(work, "b-other-note", &b, Some(&a.id)).await;
        }
        Shape::LinkCycle => {
            let a = ready("a").await;
            let b = card(work, "b", "ready", std::slice::from_ref(&a.id), None).await;
            let c = card(work, "c", "ready", std::slice::from_ref(&b.id), None).await;
            note_on(work, "a-note", &a, Some(&c.id)).await;
        }
        Shape::WaitInside => {
            let a = ready("a").await;
            let b = ready("b").await;
            blocked_by(work, &b, vec![a.id.clone()]).await;
        }
        Shape::WaitOnADuty => {
            let a = ready("a").await;
            let b = ready("b").await;
            let ship = duty(work, &a, Some("ship"), vec![]).await;
            blocked_by(work, &b, vec![ship.id.clone()]).await;
        }
        Shape::WaitOnAnotherBoard => {
            let a = ready("a").await;
            waits_on(work, &a, card_on_another_board()).await;
        }
        Shape::WaitOnNoCard => {
            let a = ready("a").await;
            waits_on(work, &a, no_card()).await;
        }
        Shape::PrivateWithTies => {
            let hidden = card(work, "hidden", "vault", &[], None).await;
            card(work, "a", "ready", std::slice::from_ref(&hidden.id), None).await;
            card(work, "sub", "ready", &[], Some(&hidden.id)).await;
        }
        Shape::Archived => {
            let a = ready("a").await;
            let c = card(work, "c", "ready", std::slice::from_ref(&a.id), None).await;
            waits_on(work, &a, c.id.clone()).await;
            work.archive_card(&c, Author::new("orch").expect("author"))
                .await
                .expect("archived");
        }
        Shape::ArchivedParent => {
            let parent = ready("parent").await;
            card(work, "sub", "ready", &[], Some(&parent.id)).await;
            card(work, "a", "ready", std::slice::from_ref(&parent.id), None).await;
            work.archive_card(&parent, Author::new("orch").expect("author"))
                .await
                .expect("archived");
        }
        Shape::Chain => {
            let a = ready("a").await;
            let b = card(work, "b", "ready", std::slice::from_ref(&a.id), None).await;
            card(work, "c", "ready", std::slice::from_ref(&b.id), None).await;
        }
        Shape::ParentsAndLinks => {
            let goal = ready("goal").await;
            let plan = card(
                work,
                "plan",
                "ready",
                std::slice::from_ref(&goal.id),
                Some(&goal.id),
            )
            .await;
            card(work, "sub", "ready", &[], Some(&plan.id)).await;
        }
    }
}

struct BoardCase {
    name: &'static str,
    shape: Shape,
    bounds: BoardGraphBounds,
    cards: &'static [&'static str],
    edges: &'static [(&'static str, &'static str, CardEdgeKind, usize)],
    left_out: CardGraphLeftOut,
}

/// Every case on its own board, read by an agent for whom `vault` is the
/// person's alone.
#[tokio::test]
async fn board_graph_cases() {
    use CardEdgeKind::{Link, Parent, Wait};
    let none = CardGraphLeftOut::default;
    let all = BoardGraphBounds::default;
    let cases = [
        BoardCase {
            name: "an empty board",
            shape: Shape::Empty,
            bounds: all(),
            cards: &[],
            edges: &[],
            left_out: none(),
        },
        BoardCase {
            name: "cards with no ties",
            shape: Shape::NoTies,
            bounds: all(),
            cards: &["a", "b"],
            edges: &[],
            left_out: none(),
        },
        BoardCase {
            name: "a parent and its sub-cards",
            shape: Shape::Parents,
            bounds: all(),
            cards: &["first", "goal", "plan", "second"],
            edges: &[
                ("first", "plan", Parent, 1),
                ("plan", "goal", Parent, 1),
                ("second", "plan", Parent, 1),
            ],
            left_out: none(),
        },
        BoardCase {
            name: "links both ways, one from a card's text and one from a comment",
            shape: Shape::LinksBothWays,
            bounds: all(),
            cards: &["a", "b"],
            edges: &[("a", "b", Link, 1), ("b", "a", Link, 1)],
            left_out: none(),
        },
        BoardCase {
            name: "a link made twice is one edge that counts both",
            shape: Shape::DuplicateLink,
            bounds: all(),
            cards: &["a", "b"],
            edges: &[("b", "a", Link, 2)],
            left_out: none(),
        },
        BoardCase {
            name: "three links between two cards are one edge with count 3",
            shape: Shape::ThreeLinks,
            bounds: all(),
            cards: &["a", "b"],
            edges: &[("b", "a", Link, 3)],
            left_out: none(),
        },
        BoardCase {
            name: "a cycle of links",
            shape: Shape::LinkCycle,
            bounds: all(),
            cards: &["a", "b", "c"],
            edges: &[
                ("a", "c", Link, 1),
                ("b", "a", Link, 1),
                ("c", "b", Link, 1),
            ],
            left_out: none(),
        },
        BoardCase {
            name: "a wait on a card of the board",
            shape: Shape::WaitInside,
            bounds: all(),
            cards: &["a", "b"],
            edges: &[("b", "a", Wait, 1)],
            left_out: none(),
        },
        BoardCase {
            name: "a wait on another card's duty is a wait on that card",
            shape: Shape::WaitOnADuty,
            bounds: all(),
            cards: &["a", "b"],
            edges: &[("b", "a", Wait, 1)],
            left_out: none(),
        },
        BoardCase {
            name: "a duty that waits on a card of another board is counted, never named",
            shape: Shape::WaitOnAnotherBoard,
            bounds: all(),
            cards: &["a"],
            edges: &[],
            left_out: CardGraphLeftOut {
                duties_unreadable: 1,
                ..none()
            },
        },
        BoardCase {
            name: "a wait on a card id that holds no card is counted, never named",
            shape: Shape::WaitOnNoCard,
            bounds: all(),
            cards: &["a"],
            edges: &[],
            left_out: CardGraphLeftOut {
                waits_out_of_sight: 1,
                ..none()
            },
        },
        BoardCase {
            name: "a private card with ties is no count, and its ties draw nothing",
            shape: Shape::PrivateWithTies,
            bounds: all(),
            cards: &["a", "sub"],
            edges: &[],
            left_out: none(),
        },
        BoardCase {
            name: "an archived card is left out by default",
            shape: Shape::Archived,
            bounds: all(),
            cards: &["a"],
            edges: &[],
            left_out: CardGraphLeftOut {
                archived: 1,
                waits_elsewhere: 1,
                ..none()
            },
        },
        BoardCase {
            name: "an archived card is taken in when asked",
            shape: Shape::Archived,
            bounds: BoardGraphBounds {
                include_archived: true,
                ..all()
            },
            cards: &["a", "c"],
            edges: &[("c", "a", Link, 1), ("a", "c", Wait, 1)],
            left_out: none(),
        },
        BoardCase {
            name: "a tie into an archived card left out is counted, so its sub-card is no top card",
            shape: Shape::ArchivedParent,
            bounds: all(),
            cards: &["a", "sub"],
            edges: &[],
            left_out: CardGraphLeftOut {
                archived: 1,
                ties: 2,
                ..none()
            },
        },
        BoardCase {
            name: "the ties into an archived parent are drawn when it is taken in",
            shape: Shape::ArchivedParent,
            bounds: BoardGraphBounds {
                include_archived: true,
                ..all()
            },
            cards: &["a", "parent", "sub"],
            edges: &[("sub", "parent", Parent, 1), ("a", "parent", Link, 1)],
            left_out: none(),
        },
        BoardCase {
            name: "a tie into a card past max_cards is counted",
            shape: Shape::Parents,
            bounds: board_bounds(2, 100, false),
            cards: &["first", "goal"],
            edges: &[],
            left_out: CardGraphLeftOut {
                cards: 2,
                ties: 1,
                ..none()
            },
        },
        BoardCase {
            name: "max_cards keeps the first cards in id order",
            shape: Shape::Chain,
            bounds: board_bounds(2, 100, false),
            cards: &["a", "b"],
            edges: &[("b", "a", Link, 1)],
            left_out: CardGraphLeftOut { cards: 1, ..none() },
        },
        BoardCase {
            name: "max_ties stops the parent read first, by from and to",
            shape: Shape::ParentsAndLinks,
            bounds: board_bounds(100, 1, false),
            cards: &["goal", "plan", "sub"],
            edges: &[("plan", "goal", Parent, 1)],
            left_out: CardGraphLeftOut {
                ties_unread: true,
                ..none()
            },
        },
        BoardCase {
            name: "max_ties keeps every parent before a link",
            shape: Shape::ParentsAndLinks,
            bounds: board_bounds(100, 2, false),
            cards: &["goal", "plan", "sub"],
            edges: &[("plan", "goal", Parent, 1), ("sub", "plan", Parent, 1)],
            left_out: CardGraphLeftOut {
                ties_unread: true,
                ..none()
            },
        },
    ];
    for case in cases {
        let (_store, work) = memory().await;
        seed(&work, case.shape).await;
        let graph = board(&work, &agent(), &case.bounds).await;
        assert_eq!(board_keys(&graph), case.cards, "{}", case.name);
        assert_eq!(board_edges(&graph), case.edges, "{}", case.name);
        assert_eq!(graph.left_out, case.left_out, "{}", case.name);
        assert!(
            graph.edges.iter().all(|e| e.entry.is_none()),
            "{}: no board edge names an entry",
            case.name
        );
        let shown = format!("{graph:?}");
        for hidden in ["hidden", "away", "never-made"] {
            assert!(!shown.contains(hidden), "{}: {shown}", case.name);
        }
    }
}

/// A store that counts every read asked of it, and hands each to the real
/// store beneath.
struct Counting {
    inner: Arc<dyn Storage>,
    reads: AtomicUsize,
    /// Edge rows the store handed out.
    edge_rows: AtomicUsize,
}

impl Counting {
    fn read(&self) {
        self.reads.fetch_add(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl Storage for Counting {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }
    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }
    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.inner.board_format()
    }
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.inner.upsert_artifact(r, m).await
    }
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.inner.get_artifact(r).await
    }
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.inner.delete_artifact(r).await
    }
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.inner.list_artifacts().await
    }
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &hylla_storage::SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.inner.record_snapshot_version(r, mapping).await
    }
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, StorageError> {
        self.inner.snapshot_versions(r).await
    }
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply(cs).await
    }
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas(cs, expect).await
    }
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.read();
        self.inner.get_node(scope, id).await
    }
    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.read();
        self.inner.get_node_at(scope, id, at).await
    }
    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.read();
        self.inner.get_node_pairs(scope, pairs).await
    }
    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<WorkCardFacts>, StorageError> {
        self.read();
        self.inner.work_card_facts_of(scope, cards, at).await
    }
    async fn work_card_places(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.read();
        self.inner.work_card_places(scope, at).await
    }
    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.read();
        self.inner.nodes_by_ids_at(scope, ids, at)
    }
    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.read();
        self.inner.node_versions_by_ids_at(scope, ids, at)
    }
    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.read();
        self.inner.work_validation_nodes_at(scope, ids, at)
    }
    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.read();
        let rows = &self.edge_rows;
        Box::pin(
            self.inner
                .edges_by_ids_at(scope, ids, incoming, kinds, at)
                .inspect(move |_| {
                    rows.fetch_add(1, Ordering::SeqCst);
                }),
        )
    }
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.read();
        self.inner.nodes(q)
    }
    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.read();
        self.inner.node_ids(q)
    }
    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.read();
        self.inner.open_nodes_with_id_prefix(scope, prefix)
    }
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.read();
        self.inner.nodes_page(q, limit, after).await
    }
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.read();
        self.inner.edges(q)
    }
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.read();
        self.inner.edges_page(q, limit, after).await
    }
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.inner.dep_drift(r).await
    }
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }
    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        self.inner.high_water(scope).await
    }
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.read();
        self.inner.search(q).await
    }
    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}

/// The edges a seeded board holds, by kind, as pairs of card indexes.
#[derive(Debug, Default)]
struct Seeded {
    parents: BTreeSet<(usize, usize)>,
    links: BTreeSet<(usize, usize)>,
    waits: BTreeSet<(usize, usize)>,
}

fn seeded_key(index: usize) -> String {
    format!("g{index:05}")
}

/// Seeds `cards` cards in one write, beside three template cards and a
/// comment: card `i` sits under card `(i - 1) / 10`, `links` links run from
/// card `j % cards` to the card `37` places on per round, and `duties`
/// duties each wait on the card three places on. Rows are copied from real
/// writes, so each reads as one.
async fn seed_board(work: &WorkGraph, cards: usize, links: usize, duties: usize) -> Seeded {
    let parent = card(work, "t-parent", "ready", &[], None).await;
    let child = card(work, "t-child", "ready", &[], Some(&parent.id)).await;
    let linker = card(
        work,
        "t-linker",
        "ready",
        std::slice::from_ref(&parent.id),
        None,
    )
    .await;
    note_on(work, "t-note", &linker, Some(&child.id)).await;
    let template_duty = duty(work, &parent, Some("template"), vec![]).await;
    let scope = Scope::Artifact(work_artifact());
    let store = work.storage();
    let card_row = store.get_node(&scope, &parent.id).await.expect("card row");
    let duty_template = store
        .get_node(&scope, &template_duty.id)
        .await
        .expect("duty row");
    let at = work.high_water().await.expect("pin");
    let edge_of = async |from: &NodeId, kind: WorkEdgeKind| -> Edge {
        let edges: Vec<Edge> = store
            .edges_by_ids_at(
                &scope,
                std::slice::from_ref(from),
                false,
                &[kind.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await
            .expect("edges");
        edges.into_iter().next().expect("a template edge")
    };
    let child_of = edge_of(&child.id, WorkEdgeKind::ChildOf).await;
    let refers_to = edge_of(&linker.id, WorkEdgeKind::RefersTo).await;

    let open = SnapshotWindow::open(next_pin(work).await);
    let ids: Vec<NodeId> = (0..cards)
        .map(|i| work.id_for(WorkNodeKind::Card, &seeded_key(i)).expect("id"))
        .collect();
    let mut nodes = Vec::with_capacity(cards + duties);
    for (i, id) in ids.iter().enumerate() {
        let mut row = card_row.clone();
        row.core.id = id.clone();
        row.core.name = seeded_key(i).into();
        let mut payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().expect("card")).expect("json");
        payload["uuid"] = serde_json::json!(format!("00000000-0000-4000-8000-{:012x}", 0x1000 + i));
        payload["title"] = serde_json::json!(format!("Title of {}", seeded_key(i)));
        row.core.content = Some(payload.to_string());
        row.version = open;
        nodes.push(row);
    }
    let mut seeded = Seeded::default();
    let mut edges = Vec::new();
    let mut tie = |template: &Edge, from: usize, to: usize| {
        let mut edge = template.clone();
        edge.from = ids[from].clone();
        edge.to = ids[to].clone();
        edge.version = open;
        edges.push(edge);
    };
    for i in 1..cards {
        seeded.parents.insert((i, (i - 1) / 10));
        tie(&child_of, i, (i - 1) / 10);
    }
    for j in 0..links {
        let from = j % cards;
        let to = (from + 37 * (j / cards + 1)) % cards;
        assert!(from != to && seeded.links.insert((from, to)), "link {j}");
        tie(&refers_to, from, to);
    }
    for k in 0..duties {
        let on = (k * 6) % cards;
        let blocker = (on + 3) % cards;
        seeded.waits.insert((on, blocker));
        nodes.push(duty_row(
            &duty_template,
            &ids[on],
            Some(format!("d{k}").as_str()),
            &[ids[blocker].clone()],
            0x10_0000 + k,
            open.snapshot_start,
        ));
    }
    store
        .apply(ChangeSet {
            scope,
            nodes,
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("seeded board");
    seeded
}

/// What one board graph read asked of the store.
struct Counted {
    /// Store reads.
    reads: usize,
    /// Edge rows the store handed out.
    edge_rows: usize,
    graph: BoardGraph,
    seeded: Seeded,
}

/// The store reads and edge rows one board graph within `bounds` asks for,
/// on a board seeded with `cards`, `links` and `duties`, and the graph
/// read.
async fn counted_read(
    cards: usize,
    links: usize,
    duties: usize,
    bounds: &BoardGraphBounds,
) -> Counted {
    let (_store, work) = memory().await;
    let seeded = seed_board(&work, cards, links, duties).await;
    let counting = Arc::new(Counting {
        inner: Arc::clone(work.storage()),
        reads: AtomicUsize::new(0),
        edge_rows: AtomicUsize::new(0),
    });
    let reader = WorkGraph::from_storage(Arc::clone(&counting) as Arc<dyn Storage>)
        .await
        .expect("reader");
    let at = reader.high_water().await.expect("pin");
    let before = counting.reads.load(Ordering::SeqCst);
    let rows_before = counting.edge_rows.load(Ordering::SeqCst);
    let graph = reader
        .board_graph_at(at, &writer_sight(), &BoardNames::default(), bounds)
        .await
        .expect("board graph");
    Counted {
        reads: counting.reads.load(Ordering::SeqCst) - before,
        edge_rows: counting.edge_rows.load(Ordering::SeqCst) - rows_before,
        graph,
        seeded,
    }
}

/// Fifteen store reads at most, whatever the board holds: the card rows, the
/// run cards' step rows, the parents, the links, three for the entries'
/// links, the duties, five to judge the duties' blockers and two for the
/// entries' cards.
const BOARD_GRAPH_READS: usize = 15;

/// A board of 2,000 cards under their parents, 3,000 links and 300 duties is
/// read in the same number of store reads as one of 20 cards, and every edge
/// it holds is drawn once.
#[tokio::test]
async fn board_graph_reads_the_same_on_twenty_cards_and_two_thousand() {
    let all = BoardGraphBounds::default();
    let few = counted_read(20, 30, 3, &all).await.reads;
    let Counted {
        reads: many,
        graph,
        seeded,
        ..
    } = counted_read(2_000, 3_000, 300, &all).await;
    assert_eq!(few, many, "store reads on 20 cards and on 2,000");
    assert!(many <= BOARD_GRAPH_READS, "{many} store reads");
    assert_eq!(
        many, 11,
        "the cards, the parents, the links, the entries' `on` and link rows, the duties \
         and the five reads that judge their blockers: this board has no run card, no \
         question and no link or blocker into an entry"
    );

    assert_eq!(
        graph.cards.len(),
        2_000 + 3,
        "the seeded cards and the templates"
    );
    assert_eq!(graph.left_out, CardGraphLeftOut::default());
    let mut drawn: [BTreeSet<(String, String)>; 3] = Default::default();
    let keys: HashMap<&NodeId, &str> = graph
        .cards
        .iter()
        .map(|c| (&c.id, c.key.as_str()))
        .collect();
    for edge in &graph.edges {
        let slot = match edge.kind {
            CardEdgeKind::Parent => 0,
            CardEdgeKind::Link => 1,
            CardEdgeKind::Wait => 2,
        };
        assert!(
            drawn[slot].insert((keys[&edge.from].to_owned(), keys[&edge.to].to_owned())),
            "one edge each: {edge:?}"
        );
    }
    let expected = |pairs: &BTreeSet<(usize, usize)>, extra: (&str, &str)| {
        let mut all: BTreeSet<(String, String)> = pairs
            .iter()
            .map(|(from, to)| (seeded_key(*from), seeded_key(*to)))
            .collect();
        all.insert((extra.0.to_owned(), extra.1.to_owned()));
        all
    };
    assert_eq!(drawn[0], expected(&seeded.parents, ("t-child", "t-parent")));
    let mut links = expected(&seeded.links, ("t-linker", "t-parent"));
    links.insert(("t-linker".to_owned(), "t-child".to_owned()));
    assert_eq!(drawn[1], links);
    let waits: BTreeSet<(String, String)> = seeded
        .waits
        .iter()
        .map(|(from, to)| (seeded_key(*from), seeded_key(*to)))
        .collect();
    assert_eq!(drawn[2], waits);
}

/// A board whose ties far outnumber `max_ties` hands out the tie rows up to
/// the bound and one more a read, never every tie, and keeps the parents
/// first, by `from`.
#[tokio::test]
async fn board_graph_tie_reads_stop_at_max_ties() {
    let whole = counted_read(2_000, 3_000, 0, &BoardGraphBounds::default()).await;
    assert!(
        whole.edge_rows > 2_000 + 3_000,
        "control: a read within the default bound takes every tie: {}",
        whole.edge_rows
    );
    let tight = counted_read(2_000, 3_000, 0, &board_bounds(5_000, 50, false)).await;
    assert!(
        tight.edge_rows <= 4 * (50 + 1),
        "{} edge rows for a bound of 50",
        tight.edge_rows
    );
    assert!(
        tight.reads <= whole.reads,
        "a cut skips the reads after it: {} and {}",
        tight.reads,
        whole.reads
    );
    assert!(
        tight.graph.left_out.ties_unread,
        "{:?}",
        tight.graph.left_out
    );
    assert_eq!(tight.graph.left_out.ties, 0, "{:?}", tight.graph.left_out);
    assert_eq!(tight.graph.cards.len(), 2_000 + 3);
    let drawn: Vec<(String, String, CardEdgeKind)> = board_edges(&tight.graph)
        .into_iter()
        .map(|(from, to, kind, _)| (from.to_owned(), to.to_owned(), kind))
        .collect();
    let first: Vec<(String, String, CardEdgeKind)> = (1..=50)
        .map(|i| {
            (
                seeded_key(i),
                seeded_key((i - 1) / 10),
                CardEdgeKind::Parent,
            )
        })
        .collect();
    assert_eq!(drawn, first, "the first parents by `from`");
    assert!(tight.seeded.parents.len() > 50);
}

/// Writes the shown cards of one board, and with `hidden` the cards in
/// `vault` beside them: a hidden parent over a shown card, a hidden sub-card
/// of a shown one, links both ways through text and comments, a duty on a
/// hidden card waiting on a shown one, a shown card's duty waiting on a hidden
/// one, and an archived hidden card. Without `hidden`, the shown card's duty
/// waits on an id that holds no card, which its duties count the same.
async fn seed_beside_hidden(work: &WorkGraph, hidden: bool) {
    let top = if hidden {
        Some(card(work, "h-top", "vault", &[], None).await)
    } else {
        None
    };
    let goal = card(work, "goal", "ready", &[], None).await;
    let mut plan_links = vec![goal.id.clone()];
    plan_links.extend(top.iter().map(|t| t.id.clone()));
    let plan = card(work, "plan", "ready", &plan_links, Some(&goal.id)).await;
    card(work, "under", "ready", &[], top.as_ref().map(|t| &t.id)).await;
    note_on(work, "plan-note", &plan, top.as_ref().map(|t| &t.id)).await;
    let old = card(work, "old", "ready", std::slice::from_ref(&plan.id), None).await;
    work.archive_card(&old, Author::new("orch").expect("author"))
        .await
        .expect("archived");
    blocked_by(work, &plan, vec![goal.id.clone()]).await;
    let waited = if hidden {
        let sub = card(
            work,
            "h-sub",
            "vault",
            std::slice::from_ref(&plan.id),
            Some(&goal.id),
        )
        .await;
        note_on(work, "h-note", &sub, Some(&goal.id)).await;
        blocked_by(work, &sub, vec![goal.id.clone()]).await;
        let gone = card(
            work,
            "h-old",
            "vault",
            std::slice::from_ref(&goal.id),
            Some(&plan.id),
        )
        .await;
        work.archive_card(&gone, Author::new("orch").expect("author"))
            .await
            .expect("archived");
        sub.id
    } else {
        no_card()
    };
    waits_on(work, &goal, waited).await;
}

/// Two boards equal but for hidden cards and their parents, links and
/// blockers read the same to the agent, whole, within each bound.
#[tokio::test]
async fn board_graph_hidden_cards_and_their_ties_change_nothing() {
    let (_alone_store, alone) = memory().await;
    seed_beside_hidden(&alone, false).await;
    let (_beside_store, beside) = memory().await;
    seed_beside_hidden(&beside, true).await;
    let all = BoardGraphBounds::default;
    for bounds in [
        all(),
        BoardGraphBounds {
            include_archived: true,
            ..all()
        },
        board_bounds(2, 20_000, false),
    ] {
        let read = board(&alone, &agent(), &bounds).await;
        assert!(!read.cards.is_empty(), "{bounds:?}");
        assert_eq!(read, board(&beside, &agent(), &bounds).await, "{bounds:?}");
    }
    let seen_whole = board(&beside, &writer_sight(), &all()).await;
    assert!(
        board_keys(&seen_whole).contains(&"h-top"),
        "control: a reader who sees the vault sees them: {:?}",
        board_keys(&seen_whole)
    );
}
