//! A card graph: the focus, its parent, its sub-cards, the cards it links
//! and that link it, and what its duties wait on, as one bounded read. A wait
//! is its own kind of edge; a card the reader may not see is counted, never
//! named.

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_settings::{BoardNames, BoardQueue, QueueStateMeans, shipped_board_queue};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{
    Assignment, AssignmentSet, Author, CardEdge, CardEdgeKind, CardGraph, CardGraphBounds,
    CardGraphLeftOut, DeclaredColumns, EntryMeta, NewCard, NewWorkNode, QueueRules, Reader, Sight,
    WaitsOnFocus, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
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
    let store = SqliteStorage::open_in_memory().await.expect("store");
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
    let artifact = work_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let mut row = work
        .storage()
        .get_node(&scope, template)
        .await
        .expect("template duty");
    let key = duty_key(&card.id, duty);
    row.core.id = NodeIdBuilder::new(&artifact)
        .segment("assignment")
        .segment(key.clone())
        .build();
    row.core.name = key.into();
    row.version = SnapshotWindow::open(next_pin(work).await);
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("template")).expect("json");
    payload["uuid"] = serde_json::json!(format!("00000000-0000-4000-8000-{serial:012x}"));
    let record = &mut payload["assignment"];
    record["card"] = serde_json::json!(card.id.as_str());
    match duty {
        Some(duty) => record["duty"] = serde_json::json!(duty),
        None => {
            record.as_object_mut().expect("a record").remove("duty");
        }
    }
    record["blocked_by"] =
        serde_json::json!(blockers.iter().map(NodeId::as_str).collect::<Vec<_>>());
    row.core.content = Some(payload.to_string());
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
